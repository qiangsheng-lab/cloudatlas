ALTER TYPE resource_type ADD VALUE IF NOT EXISTS 'vpc';
INSERT INTO ci_types(id,name,display_name,classification_id,is_builtin)
VALUES ('20000000-0000-0000-0000-000000000025','cloud_vpc','Virtual Private Cloud',
        '10000000-0000-0000-0000-000000000003',true) ON CONFLICT(id) DO NOTHING;
INSERT INTO ci_attributes(ci_type_id,name,display_name,attribute_type,is_builtin)
SELECT '20000000-0000-0000-0000-000000000025',n,label,'string',true
FROM (VALUES ('cidr_block','IPv4 CIDR'),('status','Status')) x(n,label);
INSERT INTO ci_association_kinds(id,name,display_name,description,is_directional,is_builtin)
VALUES ('30000000-0000-0000-0000-000000000007','registered_backend','Has registered backend',
        'A provider-registered server in the explicitly observed group',true,true) ON CONFLICT(id) DO NOTHING;
INSERT INTO ci_object_associations(src_ci_type_id,dst_ci_type_id,association_kind_id,cardinality)
SELECT t.id,'20000000-0000-0000-0000-000000000025','30000000-0000-0000-0000-000000000001','many_to_one'
FROM ci_types t WHERE t.organization_id IS NULL AND t.name IN ('cloud_instance','cloud_rds','cloud_lb','redis_instance','mse_gateway','mse_cluster')
ON CONFLICT(src_ci_type_id,association_kind_id,dst_ci_type_id) DO NOTHING;
INSERT INTO ci_object_associations(src_ci_type_id,dst_ci_type_id,association_kind_id,cardinality)
VALUES('20000000-0000-0000-0000-000000000006','20000000-0000-0000-0000-000000000001','30000000-0000-0000-0000-000000000007','many_to_many')
ON CONFLICT(src_ci_type_id,association_kind_id,dst_ci_type_id) DO NOTHING;
