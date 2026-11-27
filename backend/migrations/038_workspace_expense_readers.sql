-- A financial grant is specific to one source account. It grants no organization role.
CREATE TABLE workspace_expense_readers (
    workspace_id uuid NOT NULL,
    account_id uuid NOT NULL,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    PRIMARY KEY(workspace_id,user_id,account_id),
    FOREIGN KEY(workspace_id,account_id) REFERENCES cloud_accounts(workspace_id,id) ON DELETE CASCADE
);

CREATE FUNCTION workspace_expense_accounts(w uuid,u uuid)
RETURNS TABLE(id uuid, org_id uuid, name text, currency text)
LANGUAGE sql STABLE SET search_path=pg_catalog,public AS $$
    SELECT a.id,a.organization_id,a.name::text,coalesce(o.settings->>'currency','USD')
    FROM cloud_accounts a
    JOIN workspace_organizations s ON (s.workspace_id,s.organization_id)=(a.workspace_id,a.organization_id)
    JOIN organizations o ON o.id=s.organization_id AND o.deleted_at IS NULL
    WHERE a.workspace_id=w AND workspace_member(w,u)
      AND ((a.deleted_at IS NULL AND EXISTS (
            SELECT FROM workspace_expense_readers r WHERE (r.workspace_id,r.user_id,r.account_id)=(w,u,a.id)
          )) OR (EXISTS (
            SELECT FROM organization_members m WHERE (m.organization_id,m.user_id)=(o.id,u)
          ) AND NOT EXISTS (
            SELECT FROM cmdb_business_readers b WHERE (b.organization_id,b.user_id)=(o.id,u)
          ) AND (a.deleted_at IS NULL OR EXISTS (
            SELECT FROM expenses e WHERE (e.organization_id,e.cloud_account_id)=(o.id,a.id)
          ))))
$$;

CREATE FUNCTION workspace_set_expense_reader(w uuid,actor uuid,resource uuid,recipient uuid,grant_read boolean)
RETURNS boolean LANGUAGE plpgsql SET search_path=pg_catalog,public AS $$
DECLARE changed integer;
BEGIN
    IF actor IS NOT NULL AND NOT workspace_access_admin(w,actor) THEN
        RAISE EXCEPTION 'Workspace access administrator required' USING ERRCODE='42501';
    END IF;
    IF NOT EXISTS (SELECT FROM cloud_accounts WHERE workspace_id=w AND id=resource AND (NOT grant_read OR deleted_at IS NULL))
        OR (grant_read AND NOT workspace_member(w,recipient)) THEN
        RAISE EXCEPTION 'Workspace member or account unavailable' USING ERRCODE='22023';
    END IF;
    IF grant_read THEN
        INSERT INTO workspace_expense_readers(workspace_id,account_id,user_id) VALUES(w,resource,recipient) ON CONFLICT DO NOTHING;
    ELSE
        DELETE FROM workspace_expense_readers WHERE (workspace_id,account_id,user_id)=(w,resource,recipient);
    END IF;
    GET DIAGNOSTICS changed=ROW_COUNT;
    IF changed>0 THEN
        INSERT INTO workspace_access_audit(workspace_id,actor_id,source,action,kind,resource_id,subject_id)
        VALUES(w,actor,CASE WHEN actor IS NULL THEN 'operator' ELSE 'user' END,
               CASE WHEN grant_read THEN 'grant' ELSE 'revoke' END,'expense',resource,recipient);
    END IF;
    RETURN changed>0;
END $$;
