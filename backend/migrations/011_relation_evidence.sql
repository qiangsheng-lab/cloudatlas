-- A visible relation may have several independent observations.
CREATE TABLE ci_relation_evidence (
    edge_id uuid NOT NULL REFERENCES ci_instance_associations ON DELETE CASCADE,
    source_key text NOT NULL,
    rule text NOT NULL,
    first_confirmed_at timestamptz,
    last_confirmed_at timestamptz,
    run_id uuid,
    generation bigint,
    status text NOT NULL CHECK(status IN ('confirmed','review','legacy')),
    PRIMARY KEY(edge_id,source_key)
);
CREATE INDEX ci_relation_evidence_source ON ci_relation_evidence(source_key,edge_id);
INSERT INTO ci_relation_evidence(edge_id,source_key,rule,status)
SELECT id,CASE WHEN source='user' THEN 'manual' ELSE 'legacy' END,source,'legacy'
FROM ci_instance_associations;

CREATE SEQUENCE ci_relation_generation;
CREATE TABLE ci_relation_scopes (
    organization_id uuid NOT NULL REFERENCES organizations ON DELETE CASCADE,
    scope_key text NOT NULL, rule text NOT NULL,
    account_id uuid NOT NULL REFERENCES cloud_accounts ON DELETE CASCADE,
    region text, generation bigint NOT NULL,run_id uuid NOT NULL,
    complete boolean NOT NULL, checked_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY(organization_id,scope_key)
);
CREATE TABLE ci_relation_pending (
    organization_id uuid NOT NULL, scope_key text NOT NULL, rule text NOT NULL,
    source_resource_id text NOT NULL, target_resource_id text NOT NULL,
    src_ci_id uuid REFERENCES cis ON DELETE SET NULL, reason text NOT NULL,
    run_id uuid NOT NULL, updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY(organization_id,scope_key,source_resource_id,target_resource_id),
    FOREIGN KEY(organization_id,scope_key) REFERENCES ci_relation_scopes ON DELETE CASCADE
);

CREATE VIEW ci_relation_required_slots AS
SELECT e.organization_id,e.object_association_id AS definition_id,s.side,s.ci_id,e.id AS edge_id
FROM ci_instance_associations e JOIN ci_object_associations d ON d.id=e.object_association_id
CROSS JOIN LATERAL (
    SELECT 'src'::text AS side,e.src_ci_id AS ci_id WHERE d.cardinality IN ('one_to_one','many_to_one')
    UNION ALL SELECT 'dst',e.dst_ci_id WHERE d.cardinality IN ('one_to_one','one_to_many')
) s;

CREATE VIEW ci_relation_cardinality_conflicts AS
SELECT organization_id,definition_id,side,ci_id,array_agg(edge_id ORDER BY edge_id) AS edge_ids
FROM ci_relation_required_slots GROUP BY organization_id,definition_id,side,ci_id HAVING count(*)>1;

-- A NULL holder reserves a grandfathered conflict until it has been adjudicated.
CREATE TABLE ci_relation_slots (
    organization_id uuid NOT NULL REFERENCES organizations ON DELETE CASCADE,
    definition_id uuid NOT NULL REFERENCES ci_object_associations ON DELETE CASCADE,
    side text NOT NULL CHECK(side IN ('src','dst')),ci_id uuid NOT NULL REFERENCES cis ON DELETE CASCADE,
    edge_id uuid REFERENCES ci_instance_associations ON DELETE CASCADE,
    PRIMARY KEY(organization_id,definition_id,side,ci_id)
);
CREATE INDEX ci_relation_slots_edge ON ci_relation_slots(edge_id);
INSERT INTO ci_relation_slots
SELECT organization_id,definition_id,side,ci_id,CASE WHEN count(*)=1 THEN (array_agg(edge_id))[1] END
FROM ci_relation_required_slots GROUP BY organization_id,definition_id,side,ci_id;

CREATE FUNCTION ci_lock_relation_definition(o uuid,d uuid) RETURNS void LANGUAGE sql AS $$
    SELECT pg_advisory_xact_lock(hashtextextended(o::text || ':' || d::text, 0));
$$;
CREATE FUNCTION ci_rebuild_relation_slots(o uuid,d uuid) RETURNS void LANGUAGE plpgsql AS $$
BEGIN
    PERFORM ci_lock_relation_definition(o,d);
    DELETE FROM ci_relation_slots WHERE organization_id=o AND definition_id=d;
    INSERT INTO ci_relation_slots
    SELECT organization_id,definition_id,side,ci_id,CASE WHEN count(*)=1 THEN (array_agg(edge_id))[1] END
    FROM ci_relation_required_slots WHERE organization_id=o AND definition_id=d
    GROUP BY organization_id,definition_id,side,ci_id;
END $$;
CREATE FUNCTION ci_insert_relation_slots() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO ci_relation_slots
    SELECT organization_id,definition_id,side,ci_id,edge_id FROM ci_relation_required_slots
    WHERE edge_id=NEW.id ORDER BY side,ci_id;
    RETURN NEW;
END $$;
CREATE TRIGGER ci_claim_relation_slots AFTER INSERT ON ci_instance_associations
FOR EACH ROW EXECUTE FUNCTION ci_insert_relation_slots();
CREATE FUNCTION ci_resolve_old_slots() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM ci_relation_slots WHERE organization_id=OLD.organization_id
               AND definition_id=OLD.object_association_id AND edge_id IS NULL
               AND ci_id IN (OLD.src_ci_id,OLD.dst_ci_id)) THEN
        PERFORM ci_rebuild_relation_slots(OLD.organization_id,OLD.object_association_id);
    END IF;
    RETURN OLD;
END $$;
CREATE TRIGGER ci_recheck_conflicted_slot AFTER DELETE ON ci_instance_associations
FOR EACH ROW EXECUTE FUNCTION ci_resolve_old_slots();

CREATE FUNCTION ci_relation_change(e ci_instance_associations, actor uuid, action text, witness text)
RETURNS void LANGUAGE plpgsql AS $$
DECLARE detail jsonb := jsonb_build_object('action',action,'association_id',e.id,'source_key',witness,
    'src_ci_id',e.src_ci_id,'dst_ci_id',e.dst_ci_id,'object_association_id',e.object_association_id);
BEGIN
    INSERT INTO ci_audit_logs(organization_id,ci_id,user_id,operation,source,field_changes,resource_type,resource_id)
    VALUES(e.organization_id,e.src_ci_id,actor,'association',CASE WHEN actor IS NULL THEN 'discovery' ELSE 'user' END,
           detail,'ci',e.src_ci_id);
    SELECT jsonb_build_object('ci_id',c.id,'ci_name',c.name,'display_name',c.display_name,'ci_type_id',c.ci_type_id,
        'lifecycle_state',c.lifecycle_state,'cloud_provider',c.cloud_provider,'cloud_region',c.cloud_region,'extra',detail ||
            jsonb_build_object('assoc_id',e.id)) INTO detail FROM cis c WHERE c.id=e.src_ci_id;
    INSERT INTO ci_events(organization_id,event_type,ci_id,ci_name,payload)
    VALUES(e.organization_id,'ci.association_changed',e.src_ci_id,detail->>'ci_name',detail);
    INSERT INTO webhook_events(id,webhook_id,event_type,payload) SELECT gen_random_uuid(),id,'ci.association_changed',detail
    FROM webhooks WHERE organization_id=e.organization_id AND is_active AND events @> '["ci.association_changed"]'::jsonb;
END $$;

CREATE FUNCTION ci_observe_relation(o uuid,d uuid,s uuid,t uuid,k text,r text,
    run uuid,g bigint,actor uuid,props jsonb) RETURNS uuid LANGUAGE plpgsql AS $$
DECLARE edge ci_instance_associations; added boolean; prior_status text;
BEGIN
    PERFORM ci_lock_relation_definition(o,d);
    IF NOT EXISTS (SELECT 1 FROM ci_object_associations def
        JOIN ci_association_kinds kind ON kind.id=def.association_kind_id AND (kind.organization_id IS NULL OR kind.organization_id=o)
        JOIN cis a ON a.id=s AND a.organization_id=o AND a.deleted_at IS NULL AND a.ci_type_id=def.src_ci_type_id
        JOIN cis b ON b.id=t AND b.organization_id=o AND b.deleted_at IS NULL AND b.ci_type_id=def.dst_ci_type_id
        JOIN ci_types atype ON atype.id=a.ci_type_id AND atype.deleted_at IS NULL AND (atype.organization_id IS NULL OR atype.organization_id=o)
        JOIN ci_types btype ON btype.id=b.ci_type_id AND btype.deleted_at IS NULL AND (btype.organization_id IS NULL OR btype.organization_id=o)
        WHERE def.id=d AND (def.organization_id IS NULL OR def.organization_id=o) AND s<>t) THEN
        RAISE EXCEPTION 'Invalid relationship endpoints or model' USING ERRCODE='22023';
    END IF;
    SELECT * INTO edge FROM ci_instance_associations WHERE organization_id=o AND object_association_id=d AND src_ci_id=s AND dst_ci_id=t FOR UPDATE;
    IF edge.id IS NULL THEN
        INSERT INTO ci_instance_associations(organization_id,object_association_id,src_ci_id,dst_ci_id,source,created_by,meta)
        VALUES(o,d,s,t,CASE WHEN actor IS NULL THEN 'discovery' ELSE 'user' END,actor,COALESCE(props,'{}')) RETURNING * INTO edge;
    END IF;
    SELECT status INTO prior_status FROM ci_relation_evidence WHERE edge_id=edge.id AND source_key=k;
    added := NOT FOUND OR prior_status='legacy';
    INSERT INTO ci_relation_evidence(edge_id,source_key,rule,first_confirmed_at,last_confirmed_at,run_id,generation,status)
    VALUES(edge.id,k,r,now(),now(),run,g,'confirmed')
    ON CONFLICT(edge_id,source_key) DO UPDATE SET first_confirmed_at=COALESCE(ci_relation_evidence.first_confirmed_at,now()),
        last_confirmed_at=now(),run_id=excluded.run_id,generation=excluded.generation,status='confirmed';
    -- A known discovery edge can be claimed after this rule positively verifies both endpoints.
    IF actor IS NULL AND edge.source='discovery' THEN
        DELETE FROM ci_relation_evidence WHERE edge_id=edge.id AND source_key='legacy' AND rule='discovery';
        IF FOUND THEN PERFORM ci_relation_change(edge,NULL,'legacy_claimed',k); END IF;
    END IF;
    IF added THEN PERFORM ci_relation_change(edge,actor,'confirmed',k); END IF;
    RETURN edge.id;
END $$;

CREATE FUNCTION ci_withdraw_relation(o uuid,id_to_remove uuid,k text,actor uuid) RETURNS boolean LANGUAGE plpgsql AS $$
DECLARE edge ci_instance_associations;
BEGIN
    SELECT * INTO edge FROM ci_instance_associations WHERE id=id_to_remove AND organization_id=o;
    IF NOT FOUND THEN RETURN false; END IF;
    PERFORM ci_lock_relation_definition(o,edge.object_association_id);
    PERFORM 1 FROM ci_instance_associations WHERE id=id_to_remove FOR UPDATE;
    DELETE FROM ci_relation_evidence WHERE edge_id=id_to_remove AND source_key=k;
    IF NOT FOUND THEN RETURN false; END IF;
    PERFORM ci_relation_change(edge,actor,'withdrawn',k);
    IF NOT EXISTS(SELECT 1 FROM ci_relation_evidence WHERE edge_id=id_to_remove) THEN
        DELETE FROM ci_instance_associations WHERE id=id_to_remove;
    END IF;
    RETURN true;
END $$;

-- Resolve the current authoritative observation set for one account/region/rule.
-- An issue is itself an observation, so failed pages cannot retire old witnesses.
CREATE TYPE ci_relation_observation AS (
    definition_id uuid,src_ci_id uuid,dst_ci_id uuid,source_resource_id text,
    target_resource_id text,reason text
);
CREATE FUNCTION ci_reconcile_relations(o uuid,acct uuid,k text,r text,location text,
    run uuid,g bigint,coverage_complete boolean,observations jsonb) RETURNS boolean LANGUAGE plpgsql AS $$
DECLARE obs ci_relation_observation; old_edge uuid; other record; problem text; can_prune boolean;
BEGIN
    IF NOT EXISTS(SELECT 1 FROM cloud_accounts WHERE id=acct AND organization_id=o AND deleted_at IS NULL)
    THEN RAISE EXCEPTION 'Invalid relation scope' USING ERRCODE='22023'; END IF;
    can_prune := coverage_complete AND NOT EXISTS (
        SELECT 1 FROM jsonb_to_recordset(observations) AS i(reason text) WHERE i.reason IS NOT NULL);
    INSERT INTO ci_relation_scopes(organization_id,scope_key,rule,account_id,region,generation,run_id,complete)
    VALUES(o,k,r,acct,location,g,run,can_prune)
    ON CONFLICT(organization_id,scope_key) DO UPDATE SET generation=g,run_id=run,complete=excluded.complete,checked_at=now()
    WHERE ci_relation_scopes.generation<g;
    IF NOT FOUND THEN RETURN false; END IF;
    -- Always acquire definition locks in the same order across cluster transactions.
    FOR other IN
        SELECT q.d FROM (
            SELECT x.definition_id AS d FROM jsonb_populate_recordset(null::ci_relation_observation,observations) x
            UNION SELECT e.object_association_id FROM ci_relation_evidence w JOIN ci_instance_associations e ON e.id=w.edge_id
                WHERE w.source_key=k AND e.organization_id=o
        ) q WHERE q.d IS NOT NULL ORDER BY q.d
    LOOP PERFORM ci_lock_relation_definition(o,other.d); END LOOP;

    FOR obs IN SELECT * FROM jsonb_populate_recordset(null::ci_relation_observation,observations)
               ORDER BY definition_id,source_resource_id,target_resource_id LOOP
        problem := obs.reason;
        IF problem IS NULL THEN
            BEGIN
                -- Reassignment removes this collector's previous claim only. The subtransaction
                -- rolls that withdrawal back if an independent witness still holds a slot.
                IF can_prune THEN
                    FOR old_edge IN
                        SELECT DISTINCT sl.edge_id FROM ci_relation_slots sl
                        JOIN ci_relation_evidence w ON w.edge_id=sl.edge_id AND w.source_key=k
                        JOIN ci_instance_associations e ON e.id=sl.edge_id
                        WHERE sl.organization_id=o AND sl.definition_id=obs.definition_id
                          AND ((sl.side='src' AND sl.ci_id=obs.src_ci_id) OR (sl.side='dst' AND sl.ci_id=obs.dst_ci_id))
                          AND (e.src_ci_id,e.dst_ci_id) IS DISTINCT FROM (obs.src_ci_id,obs.dst_ci_id)
                          AND NOT EXISTS(SELECT 1 FROM jsonb_populate_recordset(null::ci_relation_observation,observations) x
                                WHERE (x.definition_id,x.src_ci_id,x.dst_ci_id)=(e.object_association_id,e.src_ci_id,e.dst_ci_id))
                    LOOP PERFORM ci_withdraw_relation(o,old_edge,k,NULL); END LOOP;
                END IF;
                PERFORM ci_observe_relation(o,obs.definition_id,obs.src_ci_id,obs.dst_ci_id,k,r,run,g,NULL,'{}');
            EXCEPTION WHEN unique_violation THEN problem := 'cardinality_conflict';
                      WHEN invalid_parameter_value THEN problem := 'source_or_target_inactive';
            END;
        END IF;
        IF problem IS NULL THEN
            DELETE FROM ci_relation_pending WHERE organization_id=o AND scope_key=k
                AND source_resource_id=obs.source_resource_id AND target_resource_id=obs.target_resource_id;
        ELSE
            can_prune := false;
            INSERT INTO ci_relation_pending VALUES(o,k,r,obs.source_resource_id,coalesce(obs.target_resource_id,''),
                obs.src_ci_id,problem,run,now())
            ON CONFLICT(organization_id,scope_key,source_resource_id,target_resource_id) DO UPDATE
                SET reason=excluded.reason,src_ci_id=excluded.src_ci_id,run_id=run,updated_at=now();
        END IF;
    END LOOP;
    IF coverage_complete THEN
        DELETE FROM ci_relation_pending WHERE organization_id=o AND scope_key=k AND run_id<>run;
    END IF;
    IF can_prune THEN
        FOR old_edge IN SELECT w.edge_id FROM ci_relation_evidence w JOIN ci_instance_associations e ON e.id=w.edge_id
            WHERE w.source_key=k AND e.organization_id=o AND w.generation<g ORDER BY e.object_association_id,e.id
        LOOP PERFORM ci_withdraw_relation(o,old_edge,k,NULL); END LOOP;
    ELSE
        UPDATE ci_relation_scopes SET complete=false WHERE organization_id=o AND scope_key=k;
        UPDATE ci_relation_evidence w SET status='review' FROM ci_instance_associations e
        WHERE w.edge_id=e.id AND e.organization_id=o AND w.source_key=k AND w.generation<g;
    END IF;
    RETURN true;
END $$;
