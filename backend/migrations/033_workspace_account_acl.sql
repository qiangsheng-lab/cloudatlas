-- Materialize existing directory readership per account. Revocation removes this
-- entitlement as well. Merely joining an environment no longer reveals every account.
CREATE TABLE workspace_imported_account_readers(
 workspace_id uuid NOT NULL,account_id uuid NOT NULL,organization_id uuid NOT NULL,user_id uuid NOT NULL,
 PRIMARY KEY(workspace_id,account_id,user_id),
 FOREIGN KEY(workspace_id,account_id) REFERENCES cloud_accounts(workspace_id,id) ON DELETE CASCADE,
 FOREIGN KEY(organization_id,user_id) REFERENCES organization_members(organization_id,user_id) ON DELETE CASCADE
);
INSERT INTO workspace_imported_account_readers SELECT a.workspace_id,a.id,a.organization_id,m.user_id
FROM cloud_accounts a JOIN workspace_environments e USING(organization_id,workspace_id) JOIN organization_members m USING(organization_id)
WHERE a.workspace_id IS NOT NULL AND a.deleted_at IS NULL AND NOT EXISTS(SELECT FROM cmdb_business_readers r WHERE (r.organization_id,r.user_id)=(m.organization_id,m.user_id));
CREATE FUNCTION workspace_import_account_readers() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF NEW.workspace_id IS NOT NULL AND (TG_OP='INSERT' OR OLD.workspace_id IS NULL) THEN
 INSERT INTO workspace_imported_account_readers SELECT NEW.workspace_id,NEW.id,m.organization_id,m.user_id FROM workspace_environments e
 JOIN organization_members m USING(organization_id) WHERE e.workspace_id=NEW.workspace_id AND e.organization_id=NEW.organization_id
 AND NOT EXISTS(SELECT FROM cmdb_business_readers r WHERE (r.organization_id,r.user_id)=(m.organization_id,m.user_id)) ON CONFLICT DO NOTHING;
 END IF; RETURN NULL;
END $$;
CREATE TRIGGER workspace_import_account_readers AFTER INSERT OR UPDATE OF workspace_id ON cloud_accounts FOR EACH ROW EXECUTE FUNCTION workspace_import_account_readers();
CREATE OR REPLACE FUNCTION workspace_accounts(w uuid,u uuid) RETURNS TABLE(account_id uuid,can_manage boolean,legacy_read boolean)
 LANGUAGE sql STABLE AS $$
 SELECT a.id,v.manage,(v.imported OR v.legacy_manager) FROM cloud_accounts a CROSS JOIN LATERAL (
 SELECT (a.registered_by=u OR workspace_environment_manager(a.organization_id,u,false)) IS TRUE AS manage,
 workspace_environment_manager(a.organization_id,u,false) AS legacy_manager,
 EXISTS(SELECT FROM workspace_imported_account_readers r WHERE (r.workspace_id,r.account_id,r.user_id)=(w,a.id,u))
 AND NOT EXISTS(SELECT FROM cmdb_business_readers b WHERE b.organization_id=a.organization_id AND b.user_id=u) AS imported) v
 WHERE a.workspace_id=w AND a.deleted_at IS NULL AND workspace_member(w,u) AND (v.manage OR v.imported
 OR EXISTS(SELECT FROM workspace_account_readers g WHERE (g.workspace_id,g.account_id,g.user_id)=(w,a.id,u)))
$$;
CREATE OR REPLACE FUNCTION workspace_set_reader(w uuid,actor uuid,kind text,resource uuid,recipient uuid,grant_read boolean) RETURNS boolean
 LANGUAGE plpgsql AS $$
DECLARE changed bigint; inherited bigint:=0;
BEGIN
 IF actor IS NOT NULL AND NOT workspace_access_admin(w,actor) THEN RAISE EXCEPTION 'Workspace grant administrator required' USING ERRCODE='42501'; END IF;
 IF grant_read AND NOT workspace_member(w,recipient) THEN RAISE EXCEPTION 'Select an active workspace member' USING ERRCODE='22023'; END IF;
 IF kind='account' AND EXISTS(SELECT FROM cloud_accounts WHERE workspace_id=w AND id=resource AND deleted_at IS NULL) THEN
   IF grant_read THEN INSERT INTO workspace_account_readers VALUES(w,recipient,resource) ON CONFLICT DO NOTHING;
   ELSE
    DELETE FROM workspace_imported_account_readers WHERE (workspace_id,account_id,user_id)=(w,resource,recipient);
    GET DIAGNOSTICS inherited=ROW_COUNT;
    DELETE FROM workspace_account_readers WHERE (workspace_id,account_id,user_id)=(w,resource,recipient);
   END IF;
 ELSIF kind='product' AND EXISTS(SELECT FROM workspace_products WHERE workspace_id=w AND id=resource) THEN
   IF grant_read THEN INSERT INTO workspace_product_readers VALUES(w,recipient,resource) ON CONFLICT DO NOTHING;
   ELSE DELETE FROM workspace_product_readers WHERE (workspace_id,product_id,user_id)=(w,resource,recipient); END IF;
 ELSE RAISE EXCEPTION 'Workspace resource unavailable' USING ERRCODE='22023'; END IF;
 GET DIAGNOSTICS changed=ROW_COUNT;
 IF changed+inherited>0 THEN
 INSERT INTO workspace_access_audit(workspace_id,actor_id,source,action,kind,resource_id,subject_id)
 VALUES(w,actor,CASE WHEN actor IS NULL THEN 'operator' ELSE 'user' END,CASE WHEN grant_read THEN 'grant' ELSE 'revoke' END,kind,resource,recipient);
 END IF;
 RETURN changed+inherited>0;
END $$;
