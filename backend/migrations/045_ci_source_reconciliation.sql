-- A foreign ID identifies a source observation, not a CI. Historical external IDs in
-- cis.meta have no provable connector and are presented for review on the next pull.
-- The supported bidirectional mode must fit in the existing direction column.
ALTER TABLE external_cmdb_configs ALTER COLUMN sync_direction TYPE text;
ALTER TABLE external_cmdb_sync_logs ADD COLUMN records_pending integer NOT NULL DEFAULT 0;
CREATE TABLE ci_source_records (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    ci_type_id uuid NOT NULL REFERENCES ci_types(id) ON DELETE CASCADE,
    source text NOT NULL,
    external_id text NOT NULL,
    ci_id uuid REFERENCES cis(id) ON DELETE SET NULL,
    state text NOT NULL CHECK (state IN ('linked','pending','ignored')),
    reason text,
    candidates uuid[] NOT NULL DEFAULT '{}',
    observation jsonb NOT NULL,
    version bigint NOT NULL DEFAULT 1,
    observed_at timestamptz NOT NULL DEFAULT now(),
    decision text,
    decision_reason text,
    decided_by uuid REFERENCES users(id) ON DELETE SET NULL,
    decided_at timestamptz,
    UNIQUE (organization_id,ci_type_id,source,external_id)
);
CREATE INDEX idx_ci_source_records_ci ON ci_source_records(ci_id);
CREATE INDEX idx_ci_source_records_review ON ci_source_records(organization_id,state,observed_at DESC);
CREATE TABLE ci_source_history (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    record_id uuid NOT NULL REFERENCES ci_source_records(id) ON DELETE CASCADE,
    ci_id uuid REFERENCES cis(id) ON DELETE SET NULL,
    action text NOT NULL,
    observation jsonb NOT NULL,
    actor uuid REFERENCES users(id) ON DELETE SET NULL,
    reason text,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX idx_ci_source_history_record ON ci_source_history(record_id,id DESC);
CREATE INDEX idx_ci_source_history_ci ON ci_source_history(ci_id,id DESC);
CREATE TABLE ci_field_authorities (
    organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    ci_type_id uuid NOT NULL REFERENCES ci_types(id) ON DELETE CASCADE,
    fields jsonb NOT NULL CHECK (jsonb_typeof(fields)='object'),
    PRIMARY KEY(organization_id,ci_type_id)
);
CREATE TABLE ci_field_provenance (
    ci_id uuid NOT NULL REFERENCES cis(id) ON DELETE CASCADE,
    field text NOT NULL,
    source text NOT NULL,
    value jsonb,
    PRIMARY KEY(ci_id,field)
);

-- Discovery and other unregistered writers can refresh their inventory attributes,
-- but must preserve fields already owned by a source or protected by model policy.
CREATE FUNCTION guard_ci_refresh_fields() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE locked text[]; preserved jsonb;
BEGIN
    IF current_setting('cloudatlas.manual_ci_edit',true)='on'
        OR current_setting('cloudatlas.reconciliation_write',true)='on' THEN RETURN NEW; END IF;
    SELECT array_agg(field) INTO locked FROM (
        SELECT field FROM ci_field_provenance WHERE ci_id=OLD.id AND source<>'local'
        UNION
        SELECT jsonb_object_keys(fields) FROM ci_field_authorities
        WHERE organization_id=OLD.organization_id AND ci_type_id=OLD.ci_type_id
    ) rules;
    IF locked IS NULL THEN RETURN NEW; END IF;
    IF '$name'=ANY(locked) THEN NEW.name:=OLD.name; END IF;
    IF '$display_name'=ANY(locked) THEN NEW.display_name:=OLD.display_name; END IF;
    IF '$cloud_region'=ANY(locked) THEN NEW.cloud_region:=OLD.cloud_region; END IF;
    locked:=array_remove(array_remove(array_remove(locked,'$name'),'$display_name'),'$cloud_region');
    IF cardinality(locked)>0 THEN
        SELECT coalesce(jsonb_object_agg(k,OLD.meta->k),'{}') INTO preserved
        FROM unnest(locked) k WHERE OLD.meta ? k;
        NEW.meta:=(CASE jsonb_typeof(NEW.meta) WHEN 'object' THEN NEW.meta ELSE '{}'::jsonb END - locked) || preserved;
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER guard_ci_refresh_fields BEFORE UPDATE OF meta,name,display_name,cloud_region ON cis
    FOR EACH ROW WHEN (OLD.meta IS DISTINCT FROM NEW.meta OR OLD.name IS DISTINCT FROM NEW.name OR
        OLD.display_name IS DISTINCT FROM NEW.display_name OR OLD.cloud_region IS DISTINCT FROM NEW.cloud_region)
    EXECUTE FUNCTION guard_ci_refresh_fields();

-- Keep a manual correction, including removal of an attribute, across later source
-- refreshes. This covers all existing maintenance paths that update the CI itself.
CREATE FUNCTION protect_ci_field_edits() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE old_fields jsonb; new_fields jsonb; origin text;

BEGIN
    IF current_setting('cloudatlas.reconciliation_write', true) = 'on' THEN RETURN NEW; END IF;
    origin := CASE WHEN current_setting('cloudatlas.manual_ci_edit',true)='on' THEN 'manual' ELSE 'local' END;
    IF TG_OP='INSERT' THEN old_fields := '{}'::jsonb;
    ELSE old_fields := (CASE jsonb_typeof(OLD.meta) WHEN 'object' THEN OLD.meta ELSE '{}'::jsonb END)
        || jsonb_build_object('$name',OLD.name,'$display_name',OLD.display_name,'$cloud_region',OLD.cloud_region); END IF;
    new_fields := (CASE jsonb_typeof(NEW.meta) WHEN 'object' THEN NEW.meta ELSE '{}'::jsonb END) || jsonb_build_object('$name',NEW.name,'$display_name',NEW.display_name,'$cloud_region',NEW.cloud_region);
    INSERT INTO ci_field_provenance(ci_id,field,source,value)
        SELECT NEW.id,k,origin,new_fields->k FROM jsonb_object_keys(old_fields || new_fields) k
        WHERE (old_fields->k) IS DISTINCT FROM (new_fields->k)
        AND (TG_OP<>'INSERT' OR (new_fields->k)<>'null'::jsonb)
        AND (origin='manual' OR EXISTS(SELECT 1 FROM ci_field_provenance p WHERE p.ci_id=NEW.id AND p.field=k))
        ON CONFLICT(ci_id,field) DO UPDATE SET source=EXCLUDED.source,value=EXCLUDED.value;
    RETURN NEW;
END $$;
CREATE TRIGGER protect_ci_field_edits AFTER UPDATE OF meta,name,display_name,cloud_region ON cis
    FOR EACH ROW WHEN (OLD.meta IS DISTINCT FROM NEW.meta OR OLD.name IS DISTINCT FROM NEW.name OR
        OLD.display_name IS DISTINCT FROM NEW.display_name OR OLD.cloud_region IS DISTINCT FROM NEW.cloud_region)
    EXECUTE FUNCTION protect_ci_field_edits();
CREATE TRIGGER protect_manual_ci_creation AFTER INSERT ON cis FOR EACH ROW
    WHEN (current_setting('cloudatlas.manual_ci_edit',true)='on') EXECUTE FUNCTION protect_ci_field_edits();

-- Push-only connectors will never observe a legacy object on a pull. Offer the old
-- ID as a candidate for human verification before the first outbound update.
INSERT INTO ci_source_records(organization_id,ci_type_id,source,external_id,state,reason,candidates,observation)
SELECT c.organization_id,c.ci_type_id,'external:'||cfg.id,c.meta->>'external_id','pending','legacy_external_id',
    array_agg(c.id ORDER BY c.id),jsonb_build_object('name',min(c.name),'meta','{}'::jsonb,'skip_existing',true)
FROM cis c JOIN external_cmdb_configs cfg ON cfg.organization_id=c.organization_id AND cfg.ci_type_id=c.ci_type_id
WHERE cfg.sync_direction='push' AND c.deleted_at IS NULL AND length(trim(c.meta->>'external_id')) BETWEEN 1 AND 1024
GROUP BY c.organization_id,c.ci_type_id,cfg.id,c.meta->>'external_id';
