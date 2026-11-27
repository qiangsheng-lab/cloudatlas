-- A discovery pool belongs to the workspace. Legacy host placements still reference
-- a local directory, so each storage partition materializes its own directory on use.
CREATE TABLE workspace_resource_pools (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    workspace_id uuid NOT NULL REFERENCES business_workspaces ON DELETE CASCADE,
    name text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 160)
);
CREATE INDEX workspace_resource_pools_scope ON workspace_resource_pools(workspace_id, name, id);
ALTER TABLE cmdb_host_directories
    ADD COLUMN workspace_pool_id uuid REFERENCES workspace_resource_pools,
    ADD UNIQUE (organization_id, workspace_pool_id);

CREATE FUNCTION workspace_directory_pool() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE ws uuid;
BEGIN
    SELECT workspace_id INTO ws FROM workspace_environments WHERE organization_id=NEW.organization_id
    UNION ALL SELECT workspace_id FROM workspace_inventory_scopes WHERE organization_id=NEW.organization_id;
    IF NEW.workspace_pool_id IS NOT NULL THEN
        IF NOT EXISTS (SELECT FROM workspace_resource_pools WHERE id=NEW.workspace_pool_id AND workspace_id=ws) THEN
            RAISE EXCEPTION 'Resource pool belongs to a different workspace' USING ERRCODE='23514';
        END IF;
    ELSIF ws IS NOT NULL THEN
        INSERT INTO workspace_resource_pools(id,workspace_id,name) VALUES(NEW.id,ws,NEW.name);
        NEW.workspace_pool_id := NEW.id;
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER attach_workspace_directory BEFORE INSERT OR UPDATE OF organization_id,workspace_pool_id ON cmdb_host_directories
    FOR EACH ROW EXECUTE FUNCTION workspace_directory_pool();

UPDATE cmdb_host_directories d SET workspace_pool_id=NULL
    WHERE EXISTS (SELECT FROM workspace_environments WHERE organization_id=d.organization_id)
       OR EXISTS (SELECT FROM workspace_inventory_scopes WHERE organization_id=d.organization_id);
CREATE FUNCTION workspace_adopt_directories() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE cmdb_host_directories SET workspace_pool_id=NULL
    WHERE organization_id=NEW.organization_id AND workspace_pool_id IS NULL;
    RETURN NULL;
END $$;
CREATE TRIGGER attach_environment_directories AFTER INSERT ON workspace_environments
    FOR EACH ROW EXECUTE FUNCTION workspace_adopt_directories();

CREATE FUNCTION workspace_retire_local_pool() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM workspace_resource_pools WHERE id=OLD.workspace_pool_id
        AND NOT EXISTS (SELECT FROM cmdb_host_directories WHERE workspace_pool_id=OLD.workspace_pool_id);
    RETURN NULL;
END $$;
CREATE TRIGGER retire_local_pool AFTER DELETE ON cmdb_host_directories
    FOR EACH ROW WHEN (OLD.workspace_pool_id IS NOT NULL) EXECUTE FUNCTION workspace_retire_local_pool();

CREATE FUNCTION workspace_pool_directory(w uuid, org uuid, pool uuid) RETURNS uuid LANGUAGE plpgsql AS $$
DECLARE label text; directory uuid;
BEGIN
    SELECT name INTO label FROM workspace_resource_pools WHERE id=pool AND workspace_id=w FOR UPDATE;
    IF NOT FOUND THEN RETURN NULL; END IF;
    SELECT id INTO directory FROM cmdb_host_directories WHERE organization_id=org AND workspace_pool_id=pool;
    IF directory IS NULL THEN
        WHILE EXISTS (SELECT FROM cmdb_host_directories WHERE organization_id=org AND name=label) LOOP
            label := left(label,118) || ' · ' || gen_random_uuid();
        END LOOP;
        INSERT INTO cmdb_host_directories(organization_id,name,workspace_pool_id)
        VALUES(org,label,pool) RETURNING id INTO directory;
    END IF;
    RETURN directory;
END $$;
