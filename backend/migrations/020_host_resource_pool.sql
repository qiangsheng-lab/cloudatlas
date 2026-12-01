-- Host operating placement is independent of the FinOps pool and of other service roles.
CREATE TABLE cmdb_host_directories (
 id uuid PRIMARY KEY DEFAULT gen_random_uuid(), organization_id uuid NOT NULL REFERENCES organizations ON DELETE CASCADE,
 name text NOT NULL CHECK(length(btrim(name)) BETWEEN 1 AND 160),
 UNIQUE(organization_id,id),UNIQUE(organization_id,name)
);
CREATE TABLE cmdb_host_placements (
 ci_id uuid PRIMARY KEY REFERENCES cis ON DELETE CASCADE, organization_id uuid NOT NULL REFERENCES organizations ON DELETE CASCADE,
 stage text NOT NULL CHECK(stage IN ('public','idle','deployed')), directory_id uuid,
 business_id uuid, deployment_id uuid,
 managed_binding_id uuid REFERENCES service_cis ON DELETE SET NULL,
 version bigint NOT NULL DEFAULT 1,
 FOREIGN KEY(organization_id,directory_id) REFERENCES cmdb_host_directories(organization_id,id) ON DELETE RESTRICT,
 FOREIGN KEY(organization_id,deployment_id) REFERENCES services(organization_id,id) ON DELETE RESTRICT,
 CHECK ((stage='public' AND business_id IS NULL AND deployment_id IS NULL)
  OR (stage='idle' AND business_id IS NOT NULL AND directory_id IS NULL AND deployment_id IS NULL)
  OR (stage='deployed' AND business_id IS NOT NULL AND directory_id IS NULL AND deployment_id IS NOT NULL))
);
CREATE INDEX cmdb_host_placements_scope ON cmdb_host_placements(organization_id,stage,business_id,directory_id);
CREATE TABLE cmdb_host_attribute_rules (
 id uuid PRIMARY KEY DEFAULT gen_random_uuid(),organization_id uuid NOT NULL REFERENCES organizations ON DELETE CASCADE,
 ci_type_id uuid NOT NULL REFERENCES ci_types ON DELETE CASCADE,
 deployment_id uuid, template_id uuid REFERENCES service_templates ON DELETE CASCADE,
 attributes jsonb NOT NULL CHECK(jsonb_typeof(attributes)='object' AND attributes<>'{}'),revision bigint NOT NULL DEFAULT 1,
 FOREIGN KEY(organization_id,deployment_id) REFERENCES services(organization_id,id) ON DELETE CASCADE,
 CHECK(num_nonnulls(deployment_id,template_id)=1)
);
CREATE UNIQUE INDEX cmdb_host_rule_deployment ON cmdb_host_attribute_rules(organization_id,ci_type_id,deployment_id) WHERE deployment_id IS NOT NULL;
CREATE UNIQUE INDEX cmdb_host_rule_template ON cmdb_host_attribute_rules(organization_id,ci_type_id,template_id) WHERE template_id IS NOT NULL;
CREATE TABLE cmdb_host_moves (
 id uuid PRIMARY KEY,organization_id uuid NOT NULL REFERENCES organizations ON DELETE CASCADE,
 user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,request jsonb NOT NULL,created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX cmdb_host_moves_expiry ON cmdb_host_moves(created_at);
CREATE TABLE cmdb_host_move_items (
 operation_id uuid NOT NULL REFERENCES cmdb_host_moves ON DELETE CASCADE,ci_id uuid NOT NULL,
 snapshot jsonb NOT NULL,result jsonb,PRIMARY KEY(operation_id,ci_id)
);
