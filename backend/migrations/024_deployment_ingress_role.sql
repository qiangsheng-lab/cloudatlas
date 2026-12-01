-- "ingress" is the role consumed by the service forwarding workbench. The rule
-- also covers existing single-CI, catalog, template and bulk write APIs.
CREATE FUNCTION cmdb_check_ingress_binding() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.role = 'ingress' AND NOT EXISTS (
        SELECT 1 FROM services d JOIN cis c ON c.organization_id=d.organization_id
        JOIN ci_types t ON t.id=c.ci_type_id
        WHERE d.id=NEW.service_id AND c.id=NEW.ci_id
          AND d.deleted_at IS NULL AND c.deleted_at IS NULL AND t.is_builtin AND t.name='cloud_lb'
    ) THEN
        RAISE EXCEPTION 'The ingress role requires a load balancer in the deployment environment'
              USING ERRCODE='23514', CONSTRAINT='service_ingress_load_balancer';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER service_cis_check_ingress BEFORE INSERT OR UPDATE OF role,service_id,ci_id ON service_cis
FOR EACH ROW EXECUTE FUNCTION cmdb_check_ingress_binding();
