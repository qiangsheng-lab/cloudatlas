-- A discovery run supplies its snapshotted directory only inside the CI transaction.
-- Host moves continue to own host placements; other CI types retain a resource pool independently.
CREATE TABLE workspace_ci_pool_entries (
 ci_id uuid PRIMARY KEY REFERENCES cis ON DELETE CASCADE,organization_id uuid NOT NULL REFERENCES organizations,
 directory_id uuid NOT NULL,FOREIGN KEY(organization_id,directory_id) REFERENCES cmdb_host_directories(organization_id,id)
);
CREATE FUNCTION workspace_place_discovered_ci() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE directory uuid:=nullif(current_setting('cloudatlas.discovery_pool',true),'')::uuid;
BEGIN
 IF directory IS NULL OR NEW.cloud_account_id IS NULL THEN RETURN NULL; END IF;
 IF EXISTS(SELECT FROM ci_types WHERE id=NEW.ci_type_id AND is_builtin AND name IN ('cloud_instance','on_prem_server','k8s_node')) THEN
   INSERT INTO cmdb_host_placements(ci_id,organization_id,stage,directory_id) VALUES(NEW.id,NEW.organization_id,'public',directory) ON CONFLICT(ci_id) DO NOTHING;
 ELSE
   INSERT INTO workspace_ci_pool_entries VALUES(NEW.id,NEW.organization_id,directory);
 END IF;
 RETURN NULL;
END $$;
CREATE TRIGGER place_discovered_ci AFTER INSERT ON cis FOR EACH ROW
 WHEN (nullif(current_setting('cloudatlas.discovery_pool',true),'') IS NOT NULL) EXECUTE FUNCTION workspace_place_discovered_ci();
CREATE FUNCTION workspace_check_discovery_profile() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF NOT EXISTS(SELECT FROM cloud_accounts WHERE id=NEW.account_id AND organization_id=NEW.organization_id AND workspace_id IS NOT NULL) THEN
  RAISE EXCEPTION 'Discovery profile scope differs from account' USING ERRCODE='23514';
 END IF; RETURN NEW;
END $$;
CREATE TRIGGER check_workspace_discovery_profile BEFORE INSERT OR UPDATE ON workspace_discovery_profiles
 FOR EACH ROW EXECUTE FUNCTION workspace_check_discovery_profile();
CREATE FUNCTION workspace_check_set() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF NEW.product_id IS NOT NULL AND NOT EXISTS(SELECT FROM workspace_products p JOIN workspace_environments e ON e.workspace_id=p.workspace_id
 WHERE p.id=NEW.product_id AND e.organization_id=NEW.organization_id) THEN
  RAISE EXCEPTION 'Set business outside workspace' USING ERRCODE='23514';
 END IF; RETURN NEW;
END $$;
CREATE TRIGGER check_workspace_set BEFORE INSERT OR UPDATE OF product_id,organization_id ON cmdb_cluster_instances FOR EACH ROW EXECUTE FUNCTION workspace_check_set();
