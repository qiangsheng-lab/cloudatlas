-- A workspace owns cloud connections. organization_id is the collector and billing
-- partition retained for old jobs and inventory. A new connection gets neutral storage.
CREATE TABLE workspace_inventory_scopes (
 workspace_id uuid PRIMARY KEY REFERENCES business_workspaces ON DELETE CASCADE,
 organization_id uuid NOT NULL UNIQUE REFERENCES organizations
);
CREATE TABLE workspace_directory_members (
 workspace_id uuid NOT NULL REFERENCES business_workspaces ON DELETE CASCADE,
 user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
 access_admin boolean NOT NULL DEFAULT false, PRIMARY KEY(workspace_id,user_id)
);
ALTER TABLE cloud_accounts ADD COLUMN workspace_id uuid REFERENCES business_workspaces,
 ADD COLUMN registered_by uuid REFERENCES users ON DELETE SET NULL,
 ADD COLUMN credential_status text CHECK(credential_status IN ('configured','empty','unavailable')),
 ADD COLUMN access_key_tail varchar(4), ADD COLUMN credential_revision text,
 ADD UNIQUE(workspace_id,id);
UPDATE cloud_accounts a SET workspace_id=e.workspace_id FROM workspace_environments e WHERE e.organization_id=a.organization_id;
CREATE INDEX workspace_accounts_listing ON cloud_accounts(workspace_id,name,id) WHERE deleted_at IS NULL;

CREATE FUNCTION workspace_account_scope() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE owner_ws uuid;
BEGIN
 SELECT workspace_id INTO owner_ws FROM workspace_environments WHERE organization_id=NEW.organization_id
 UNION ALL SELECT workspace_id FROM workspace_inventory_scopes WHERE organization_id=NEW.organization_id;
 IF NEW.workspace_id IS NULL THEN NEW.workspace_id:=owner_ws;
 ELSIF NEW.workspace_id IS DISTINCT FROM owner_ws THEN RAISE EXCEPTION 'Account storage outside workspace' USING ERRCODE='23514'; END IF;
 IF NEW.credential_revision IS DISTINCT FROM md5(NEW.credentials_enc) THEN
   NEW.credential_status:=NULL; NEW.access_key_tail:=NULL; NEW.credential_revision:=NULL;
 END IF;
 RETURN NEW;
END $$;
CREATE TRIGGER workspace_account_scope BEFORE INSERT OR UPDATE OF organization_id,workspace_id,credentials_enc,credential_revision ON cloud_accounts
 FOR EACH ROW EXECUTE FUNCTION workspace_account_scope();
CREATE FUNCTION workspace_link_existing_accounts() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN UPDATE cloud_accounts SET workspace_id=NEW.workspace_id WHERE organization_id=NEW.organization_id AND workspace_id IS NULL; RETURN NULL; END $$;
CREATE TRIGGER link_existing_workspace_accounts AFTER INSERT ON workspace_environments FOR EACH ROW EXECUTE FUNCTION workspace_link_existing_accounts();

CREATE TABLE workspace_account_readers (
 workspace_id uuid NOT NULL,user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,account_id uuid NOT NULL,
 PRIMARY KEY(workspace_id,account_id,user_id), FOREIGN KEY(workspace_id,account_id) REFERENCES cloud_accounts(workspace_id,id) ON DELETE CASCADE
);
CREATE TABLE workspace_product_readers (
 workspace_id uuid NOT NULL,user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,product_id uuid NOT NULL,
 PRIMARY KEY(workspace_id,product_id,user_id), FOREIGN KEY(workspace_id,product_id) REFERENCES workspace_products(workspace_id,id) ON DELETE CASCADE
);
CREATE TABLE workspace_access_audit (
 id uuid PRIMARY KEY DEFAULT gen_random_uuid(),workspace_id uuid NOT NULL REFERENCES business_workspaces,
 actor_id uuid REFERENCES users, source text NOT NULL, action text NOT NULL,kind text NOT NULL,resource_id uuid NOT NULL,
 subject_id uuid,details jsonb NOT NULL DEFAULT '{}',created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX workspace_access_history ON workspace_access_audit(workspace_id,created_at DESC);
CREATE FUNCTION workspace_member(w uuid,u uuid) RETURNS boolean LANGUAGE sql STABLE AS $$
 SELECT EXISTS(SELECT FROM users WHERE id=u AND is_active AND deleted_at IS NULL) AND
 (EXISTS(SELECT FROM workspace_directory_members WHERE workspace_id=w AND user_id=u) OR
 EXISTS(SELECT FROM workspace_environments e JOIN organization_members m USING(organization_id) JOIN organizations o ON o.id=e.organization_id
 WHERE e.workspace_id=w AND m.user_id=u AND o.deleted_at IS NULL))
$$;
CREATE FUNCTION workspace_access_admin(w uuid,u uuid) RETURNS boolean LANGUAGE sql STABLE AS $$
 SELECT workspace_member(w,u) AND EXISTS(SELECT FROM workspace_directory_members WHERE workspace_id=w AND user_id=u AND access_admin)
$$;
CREATE FUNCTION workspace_environment_manager(o uuid,u uuid,cmdb boolean) RETURNS boolean LANGUAGE sql STABLE AS $$
 SELECT EXISTS(SELECT FROM organization_members m JOIN user_roles ur USING(organization_id,user_id)
 JOIN roles r ON r.id=ur.role_id AND (r.organization_id IS NULL OR r.organization_id=o)
 JOIN users usr ON usr.id=m.user_id AND usr.is_active AND usr.deleted_at IS NULL
 WHERE m.organization_id=o AND m.user_id=u AND (lower(r.name) IN ('owner','admin','finops') OR (cmdb AND lower(r.name) IN ('cmdb editor','cmdb_editor'))))
 AND NOT EXISTS(SELECT FROM cmdb_business_readers WHERE organization_id=o AND user_id=u)
$$;
CREATE FUNCTION workspace_accounts(w uuid,u uuid) RETURNS TABLE(account_id uuid,can_manage boolean,legacy_read boolean)
 LANGUAGE sql STABLE AS $$
 SELECT a.id,v.manage,v.local_read FROM cloud_accounts a CROSS JOIN LATERAL (
 SELECT (a.registered_by=u OR workspace_environment_manager(a.organization_id,u,false)) IS TRUE AS manage,
 EXISTS(SELECT FROM organization_members m WHERE m.organization_id=a.organization_id AND m.user_id=u)
 AND NOT EXISTS(SELECT FROM cmdb_business_readers r WHERE r.organization_id=a.organization_id AND r.user_id=u) AS local_read) v
 WHERE a.workspace_id=w AND a.deleted_at IS NULL AND workspace_member(w,u)
 AND (v.manage OR v.local_read OR EXISTS(SELECT FROM workspace_account_readers g WHERE (g.workspace_id,g.account_id,g.user_id)=(w,a.id,u)))
$$;

CREATE FUNCTION workspace_set_reader(w uuid,actor uuid,kind text,resource uuid,recipient uuid,grant_read boolean) RETURNS boolean
 LANGUAGE plpgsql AS $$
DECLARE changed bigint;
BEGIN
 IF actor IS NOT NULL AND NOT workspace_access_admin(w,actor) THEN RAISE EXCEPTION 'Workspace grant administrator required' USING ERRCODE='42501'; END IF;
 IF grant_read AND NOT workspace_member(w,recipient) THEN RAISE EXCEPTION 'Select an active workspace member' USING ERRCODE='22023'; END IF;
 IF kind='account' AND EXISTS(SELECT FROM cloud_accounts WHERE workspace_id=w AND id=resource AND deleted_at IS NULL) THEN
   IF grant_read THEN INSERT INTO workspace_account_readers VALUES(w,recipient,resource) ON CONFLICT DO NOTHING;
   ELSE DELETE FROM workspace_account_readers WHERE (workspace_id,account_id,user_id)=(w,resource,recipient); END IF;
 ELSIF kind='product' AND EXISTS(SELECT FROM workspace_products WHERE workspace_id=w AND id=resource) THEN
   IF grant_read THEN INSERT INTO workspace_product_readers VALUES(w,recipient,resource) ON CONFLICT DO NOTHING;
   ELSE DELETE FROM workspace_product_readers WHERE (workspace_id,product_id,user_id)=(w,resource,recipient); END IF;
 ELSE RAISE EXCEPTION 'Workspace resource unavailable' USING ERRCODE='22023'; END IF;
 GET DIAGNOSTICS changed = ROW_COUNT;
 IF changed>0 THEN
 INSERT INTO workspace_access_audit(workspace_id,actor_id,source,action,kind,resource_id,subject_id)
 VALUES(w,actor,CASE WHEN actor IS NULL THEN 'operator' ELSE 'user' END,CASE WHEN grant_read THEN 'grant' ELSE 'revoke' END,kind,resource,recipient);
 END IF;
 RETURN changed>0;
END $$;

-- Set environment is independent of the cloud account and of Kubernetes cluster names.
ALTER TABLE cmdb_cluster_instances ALTER COLUMN revision_id DROP NOT NULL,
 ADD COLUMN product_id uuid REFERENCES workspace_products ON DELETE RESTRICT,
 ADD COLUMN bk_set_env smallint CHECK(bk_set_env IN (1,2,3)),
 ADD CONSTRAINT workspace_set_business_env CHECK ((product_id IS NULL)=(bk_set_env IS NULL));
CREATE UNIQUE INDEX cmdb_business_set_identity ON cmdb_cluster_instances(organization_id,product_id,name) WHERE product_id IS NOT NULL;
CREATE TABLE workspace_deployment_assets (
 workspace_id uuid NOT NULL REFERENCES business_workspaces ON DELETE CASCADE,
 deployment_id uuid NOT NULL REFERENCES services ON DELETE CASCADE,ci_id uuid NOT NULL REFERENCES cis ON DELETE CASCADE,
 created_by uuid REFERENCES users,PRIMARY KEY(deployment_id,ci_id)
);
CREATE TABLE workspace_discovery_profiles (
 account_id uuid PRIMARY KEY REFERENCES cloud_accounts ON DELETE CASCADE, organization_id uuid NOT NULL REFERENCES organizations,
 regions text[] NOT NULL DEFAULT '{}',directory_id uuid,
 FOREIGN KEY(organization_id,directory_id) REFERENCES cmdb_host_directories(organization_id,id) ON DELETE RESTRICT
);
CREATE FUNCTION workspace_catalog_access(w uuid,u uuid) RETURNS TABLE(service_id uuid,product_id uuid,product_grant boolean)
 LANGUAGE sql STABLE AS $$
 SELECT s.id,a.product_id,g.user_id IS NOT NULL FROM workspace_catalog_services s
 LEFT JOIN workspace_applications a ON (a.workspace_id,a.id)=(s.workspace_id,s.application_id)
 LEFT JOIN workspace_product_readers g ON (g.workspace_id,g.product_id,g.user_id)=(w,a.product_id,u)
 WHERE s.workspace_id=w AND workspace_member(w,u) AND (g.user_id IS NOT NULL OR EXISTS(
 SELECT FROM workspace_environments e JOIN organization_members m USING(organization_id)
 WHERE e.workspace_id=w AND m.user_id=u AND (NOT EXISTS(SELECT FROM cmdb_business_readers r WHERE (r.organization_id,r.user_id)=(e.organization_id,u))
 OR EXISTS(SELECT FROM cmdb_business_grants b WHERE (b.organization_id,b.user_id)=(e.organization_id,u) AND
 ((b.dimension='team' AND b.subject_id=s.team_id) OR (b.dimension='product' AND b.subject_id=a.product_id))))))
$$;
CREATE FUNCTION workspace_deployment_access(w uuid,u uuid) RETURNS TABLE(deployment_id uuid,org_id uuid,service_id uuid,product_id uuid,local_read boolean)
 LANGUAGE sql STABLE AS $$
 SELECT d.id,d.organization_id,m.catalog_service_id,a.product_id,r.local_read FROM workspace_service_deployments m
 JOIN services d ON (d.id,d.organization_id)=(m.deployment_id,m.organization_id) AND d.deleted_at IS NULL
 JOIN workspace_catalog_access(w,u) a ON a.service_id=m.catalog_service_id
 JOIN workspace_catalog_services s ON (s.workspace_id,s.id)=(w,m.catalog_service_id)
 CROSS JOIN LATERAL (SELECT EXISTS(SELECT FROM organization_members om WHERE om.organization_id=d.organization_id AND om.user_id=u)
 AND (NOT EXISTS(SELECT FROM cmdb_business_readers b WHERE b.organization_id=d.organization_id AND b.user_id=u)
 OR EXISTS(SELECT FROM cmdb_business_grants g WHERE g.organization_id=d.organization_id AND g.user_id=u AND
 ((g.dimension='product' AND g.subject_id=a.product_id) OR (g.dimension='team' AND g.subject_id=s.team_id)))) AS local_read) r
 WHERE m.workspace_id=w AND (a.product_grant OR r.local_read)
$$;
