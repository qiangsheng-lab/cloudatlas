CREATE FUNCTION workspace_assign_set(org uuid,product uuid,dep uuid,set_name text,environment smallint,module text,expected uuid)
RETURNS uuid LANGUAGE plpgsql AS $$
DECLARE current_slot cmdb_cluster_slots; target uuid;
BEGIN
 PERFORM 1 FROM services d JOIN workspace_service_deployments m ON (m.organization_id,m.deployment_id)=(d.organization_id,d.id)
 JOIN workspace_catalog_services s ON (s.workspace_id,s.id)=(m.workspace_id,m.catalog_service_id)
 JOIN workspace_applications a ON (a.workspace_id,a.id)=(s.workspace_id,s.application_id)
 WHERE d.id=dep AND d.organization_id=org AND d.deleted_at IS NULL AND a.product_id=product FOR UPDATE OF d,m;
 IF NOT FOUND THEN RAISE EXCEPTION 'Deployment business differs' USING ERRCODE='23514'; END IF;
 SELECT * INTO current_slot FROM cmdb_cluster_slots WHERE organization_id=org AND deployment_id=dep FOR UPDATE;
 IF current_slot.instance_id IS DISTINCT FROM expected THEN RAISE EXCEPTION 'Stale Set binding' USING ERRCODE='40001'; END IF;
 IF EXISTS(SELECT FROM cmdb_cluster_instances WHERE id=current_slot.instance_id AND revision_id IS NOT NULL) THEN
  -- A template continues to own its module slots; a maintainer can classify its existing Set.
  IF NOT EXISTS(SELECT FROM cmdb_cluster_instances WHERE id=current_slot.instance_id AND name=set_name AND current_slot.module_key=module)
   OR EXISTS(SELECT FROM cmdb_cluster_slots slot LEFT JOIN workspace_service_deployments m ON m.deployment_id=slot.deployment_id
    LEFT JOIN workspace_services s ON s.id=m.catalog_service_id LEFT JOIN workspace_applications a ON a.id=s.application_id
    WHERE slot.instance_id=current_slot.instance_id AND a.product_id IS DISTINCT FROM product) THEN
   RAISE EXCEPTION 'Manage template module membership through its template' USING ERRCODE='23514';
  END IF;
  UPDATE cmdb_cluster_instances SET product_id=product,bk_set_env=environment WHERE id=current_slot.instance_id AND (product_id IS NULL OR (product_id,bk_set_env)=(product,environment));
  IF NOT FOUND THEN RAISE EXCEPTION 'Set classification conflicts' USING ERRCODE='23514'; END IF;
  RETURN current_slot.instance_id;
 END IF;
 INSERT INTO cmdb_cluster_instances(id,organization_id,name,product_id,bk_set_env)
 VALUES(gen_random_uuid(),org,set_name,product,environment)
 ON CONFLICT(organization_id,product_id,name) WHERE product_id IS NOT NULL DO UPDATE SET name=excluded.name
 WHERE cmdb_cluster_instances.bk_set_env=excluded.bk_set_env AND cmdb_cluster_instances.revision_id IS NULL RETURNING id INTO target;
 IF target IS NULL THEN RAISE EXCEPTION 'Set classification conflicts' USING ERRCODE='23514'; END IF;
 DELETE FROM cmdb_cluster_slots WHERE organization_id=org AND deployment_id=dep;
 INSERT INTO cmdb_cluster_slots(organization_id,instance_id,module_key,deployment_id) VALUES(org,target,module,dep);
 RETURN target;
END $$;
