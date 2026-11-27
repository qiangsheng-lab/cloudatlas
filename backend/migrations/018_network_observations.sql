ALTER TYPE resource_type ADD VALUE IF NOT EXISTS 'eni';
INSERT INTO ci_types(id,name,display_name,classification_id,is_builtin)
VALUES ('20000000-0000-0000-0000-000000000026','cloud_eni','Elastic network interface','10000000-0000-0000-0000-000000000003',true)
ON CONFLICT(id) DO NOTHING;
INSERT INTO ci_object_associations(src_ci_type_id,dst_ci_type_id,association_kind_id,cardinality)
SELECT lb.id,t.id,k.id,'many_to_many' FROM ci_types lb,ci_types t,ci_association_kinds k
WHERE lb.organization_id IS NULL AND lb.name='cloud_lb' AND t.organization_id IS NULL AND t.name IN ('cloud_eni','k8s_pod','k8s_node')
AND k.organization_id IS NULL AND k.name='registered_backend'
ON CONFLICT(src_ci_type_id,association_kind_id,dst_ci_type_id) DO NOTHING;

CREATE TABLE ci_network_cluster_scans (
    organization_id uuid NOT NULL REFERENCES organizations ON DELETE CASCADE,
    account_id uuid NOT NULL REFERENCES cloud_accounts ON DELETE CASCADE, region text NOT NULL, vpc_id text NOT NULL,
    cluster_id text NOT NULL, generation bigint NOT NULL, complete boolean NOT NULL,
    PRIMARY KEY(organization_id,account_id,cluster_id)
);
CREATE TABLE ci_network_k8s_identities (
    organization_id uuid NOT NULL, account_id uuid NOT NULL, cluster_id text NOT NULL,
    ci_id uuid NOT NULL REFERENCES cis ON DELETE CASCADE, uid text NOT NULL CHECK(uid<>''), kind text NOT NULL CHECK(kind IN ('pod','node')),
    ips inet[] NOT NULL, instance_id text, generation bigint NOT NULL, active boolean NOT NULL,
    PRIMARY KEY(organization_id,account_id,cluster_id,ci_id),
    FOREIGN KEY(organization_id,account_id,cluster_id) REFERENCES ci_network_cluster_scans ON DELETE CASCADE
);
CREATE INDEX ci_network_k8s_ips ON ci_network_k8s_identities USING gin(ips) WHERE active;

CREATE TABLE ci_network_lb_scans (
    organization_id uuid NOT NULL REFERENCES organizations ON DELETE CASCADE,
    account_id uuid NOT NULL REFERENCES cloud_accounts ON DELETE CASCADE,
    lb_ci_id uuid PRIMARY KEY REFERENCES cis ON DELETE CASCADE, region text NOT NULL,vpc_id text,product text NOT NULL,
    generation bigint NOT NULL, run_id uuid NOT NULL,complete boolean NOT NULL,observed_at timestamptz NOT NULL DEFAULT now(),issues jsonb NOT NULL
);
CREATE INDEX ci_network_lb_scopes ON ci_network_lb_scans(organization_id,account_id,region,product);
CREATE TABLE ci_network_members (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),lb_ci_id uuid NOT NULL REFERENCES ci_network_lb_scans ON DELETE CASCADE,
    member_key text NOT NULL, group_id text NOT NULL,group_kind text NOT NULL,target_type text NOT NULL,target_id text NOT NULL,
    server_ip inet, port integer,weight integer,role text,registration_status text,health text,bindings jsonb NOT NULL,
    target_ci_id uuid REFERENCES cis ON DELETE SET NULL,infra_ci_id uuid REFERENCES cis ON DELETE SET NULL,
    target_uid text, edge_id uuid REFERENCES ci_instance_associations ON DELETE SET NULL,
    resolution text NOT NULL,status text NOT NULL CHECK(status IN ('confirmed','review','withdrawn')),
    forwarding boolean NOT NULL DEFAULT false,
    generation bigint NOT NULL,run_id uuid NOT NULL,confirmed_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE(lb_ci_id,member_key)
);
CREATE INDEX ci_network_members_edges ON ci_network_members(edge_id) WHERE status<>'withdrawn';
CREATE INDEX ci_network_members_forwarding ON ci_network_members(edge_id) WHERE forwarding AND status='confirmed';
CREATE INDEX ci_network_members_uid ON ci_network_members(target_ci_id) WHERE target_uid IS NOT NULL AND status<>'withdrawn';

-- Invalidate a prior incarnation even when the later provider listing is partial.
-- A replacement Pod with the same namespace/name must never inherit a previous UID's proof.
CREATE FUNCTION ci_expire_replaced_network_targets(o uuid,acct uuid,cluster text) RETURNS void LANGUAGE plpgsql AS $$
DECLARE vanished record;
BEGIN
    FOR vanished IN
        WITH replaced AS MATERIALIZED (
            SELECT m.id,m.edge_id,s.region,s.lb_ci_id
            FROM ci_network_members m JOIN ci_network_lb_scans s ON s.lb_ci_id=m.lb_ci_id
            JOIN ci_network_k8s_identities i ON i.ci_id=m.target_ci_id AND i.organization_id=s.organization_id AND i.account_id=s.account_id
            WHERE s.organization_id=o AND s.account_id=acct AND i.cluster_id=cluster
                AND m.target_uid IS NOT NULL AND m.status<>'withdrawn'
                AND (i.uid<>m.target_uid OR NOT i.active OR (m.server_ip IS NOT NULL AND NOT m.server_ip=ANY(i.ips)))
        ), cleared AS (
            UPDATE ci_network_members m SET resolution='identity_replaced',status='review',forwarding=false,
                target_ci_id=NULL,target_uid=NULL,edge_id=NULL
            FROM replaced r WHERE m.id=r.id RETURNING r.edge_id,r.region,r.lb_ci_id
        ) SELECT DISTINCT * FROM cleared WHERE edge_id IS NOT NULL ORDER BY edge_id
    LOOP
        IF NOT EXISTS(SELECT FROM ci_network_members m WHERE m.edge_id=vanished.edge_id AND m.lb_ci_id=vanished.lb_ci_id AND m.status<>'withdrawn') THEN
            PERFORM ci_withdraw_relation(o,vanished.edge_id,
                'aliyun/'||acct||'/'||vanished.region||'/registrations/'||vanished.lb_ci_id,NULL);
        END IF;
    END LOOP;
END $$;
CREATE TABLE ci_network_withdrawals (
    account_id uuid PRIMARY KEY REFERENCES cloud_accounts ON DELETE CASCADE,
    generation bigint NOT NULL
);
