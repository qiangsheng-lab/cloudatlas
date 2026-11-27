ALTER TYPE resource_type ADD VALUE IF NOT EXISTS 'mse_cluster';
ALTER TYPE resource_type ADD VALUE IF NOT EXISTS 'mse_gateway';
ALTER TYPE resource_type ADD VALUE IF NOT EXISTS 'mse_namespace';
ALTER TYPE resource_type ADD VALUE IF NOT EXISTS 'mse_application';
ALTER TYPE resource_type ADD VALUE IF NOT EXISTS 'redis_instance';
ALTER TYPE resource_type ADD VALUE IF NOT EXISTS 'mongodb_instance';
ALTER TYPE resource_type ADD VALUE IF NOT EXISTS 'nas_filesystem';
ALTER TYPE resource_type ADD VALUE IF NOT EXISTS 'quickbi_workspace';
ALTER TYPE resource_type ADD VALUE IF NOT EXISTS 'maxcompute_project';

INSERT INTO ci_classifications (id, name, display_name, description, sort_order, is_builtin) VALUES
    ('10000000-0000-0000-0000-000000000008', 'cloud_middleware', 'Middleware and Microservices', 'Service registries and microservice governance', 80, true),
    ('10000000-0000-0000-0000-000000000009', 'cloud_analytics', 'Data Analytics', 'Data processing projects and business intelligence workspaces', 90, true)
ON CONFLICT (id) DO NOTHING;

-- The discovery adapter uses these same resource type names. Their stable UUIDs
-- identify the built-in models for every workspace, alongside the original ECS models.
INSERT INTO ci_types (id, name, display_name, classification_id, cloud_provider, is_builtin) VALUES
    ('20000000-0000-0000-0000-000000000016', 'mse_cluster', 'MSE Registry Cluster', '10000000-0000-0000-0000-000000000008', 'alibaba', true),
    ('20000000-0000-0000-0000-000000000017', 'mse_gateway', 'MSE Cloud-native Gateway', '10000000-0000-0000-0000-000000000003', 'alibaba', true),
    ('20000000-0000-0000-0000-000000000018', 'mse_namespace', 'MSE Governance Namespace', '10000000-0000-0000-0000-000000000008', 'alibaba', true),
    ('20000000-0000-0000-0000-000000000019', 'mse_application', 'MSE Governance Application', '10000000-0000-0000-0000-000000000008', 'alibaba', true),
    ('20000000-0000-0000-0000-000000000020', 'redis_instance', 'Redis / Tair Instance', '10000000-0000-0000-0000-000000000005', 'alibaba', true),
    ('20000000-0000-0000-0000-000000000021', 'mongodb_instance', 'MongoDB Instance', '10000000-0000-0000-0000-000000000005', 'alibaba', true),
    ('20000000-0000-0000-0000-000000000022', 'nas_filesystem', 'NAS File System', '10000000-0000-0000-0000-000000000002', 'alibaba', true),
    ('20000000-0000-0000-0000-000000000023', 'quickbi_workspace', 'Quick BI Workspace', '10000000-0000-0000-0000-000000000009', 'alibaba', true),
    ('20000000-0000-0000-0000-000000000024', 'maxcompute_project', 'MaxCompute Project', '10000000-0000-0000-0000-000000000009', 'alibaba', true)
ON CONFLICT (id) DO NOTHING;

WITH attributes (model, name, label, position) AS (VALUES
    ('mse_cluster', 'native_id', 'Instance ID', 10),
    ('mse_cluster', 'engine', 'Engine', 20),
    ('mse_cluster', 'status', 'Status', 30),
    ('mse_cluster', 'engine_version', 'Engine version', 40),
    ('mse_cluster', 'vpc_id', 'VPC ID', 50),
    ('mse_gateway', 'native_id', 'Gateway ID', 10),
    ('mse_gateway', 'status', 'Status', 20),
    ('mse_gateway', 'gateway_type', 'Gateway type', 30),
    ('mse_gateway', 'gateway_version', 'Gateway version', 40),
    ('mse_gateway', 'vpc_id', 'VPC ID', 50),
    ('mse_namespace', 'native_id', 'Namespace identifier', 10),
    ('mse_namespace', 'namespace', 'Governance namespace', 20),
    ('mse_namespace', 'version', 'Version', 30),
    ('mse_application', 'native_id', 'Application ID', 10),
    ('mse_application', 'namespace', 'Governance namespace', 20),
    ('mse_application', 'status', 'Status', 30),
    ('mse_application', 'language', 'Language', 40),
    ('redis_instance', 'native_id', 'Instance ID', 10),
    ('redis_instance', 'engine', 'Engine', 20),
    ('redis_instance', 'instance_class', 'Instance class', 30),
    ('redis_instance', 'status', 'Status', 40),
    ('redis_instance', 'engine_version', 'Engine version', 50),
    ('redis_instance', 'zone_id', 'Zone ID', 60),
    ('redis_instance', 'vpc_id', 'VPC ID', 70),
    ('mongodb_instance', 'native_id', 'Instance ID', 10),
    ('mongodb_instance', 'engine', 'Engine', 20),
    ('mongodb_instance', 'instance_class', 'Instance class', 30),
    ('mongodb_instance', 'status', 'Status', 40),
    ('mongodb_instance', 'engine_version', 'Engine version', 50),
    ('mongodb_instance', 'zone_id', 'Zone ID', 60),
    ('nas_filesystem', 'native_id', 'File system ID', 10),
    ('nas_filesystem', 'file_system_type', 'File system type', 20),
    ('nas_filesystem', 'protocol_type', 'Protocol', 30),
    ('nas_filesystem', 'storage_type', 'Storage type', 40),
    ('nas_filesystem', 'status', 'Status', 50),
    ('nas_filesystem', 'zone_id', 'Zone ID', 60),
    ('quickbi_workspace', 'native_id', 'Workspace ID', 10),
    ('quickbi_workspace', 'organization_id', 'Quick BI organization ID', 20),
    ('maxcompute_project', 'native_id', 'Project name', 10),
    ('maxcompute_project', 'project_type', 'Project type', 20),
    ('maxcompute_project', 'status', 'Status', 30),
    ('maxcompute_project', 'default_quota', 'Default quota', 40)
)
INSERT INTO ci_attributes (ci_type_id, name, display_name, attribute_type, sort_order, is_builtin)
SELECT t.id, a.name, a.label, 'string', a.position, true
FROM attributes a
JOIN ci_types t ON t.name = a.model AND t.organization_id IS NULL
    AND t.is_builtin AND t.cloud_provider = 'alibaba' AND t.deleted_at IS NULL
ON CONFLICT (ci_type_id, name) DO NOTHING;

INSERT INTO ci_object_associations (src_ci_type_id, association_kind_id, dst_ci_type_id, cardinality)
VALUES ('20000000-0000-0000-0000-000000000018', '30000000-0000-0000-0000-000000000005',
        '20000000-0000-0000-0000-000000000019', 'one_to_many')
ON CONFLICT (src_ci_type_id, association_kind_id, dst_ci_type_id) DO NOTHING;
