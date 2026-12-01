-- The overview and its drill-down share the same live endpoints and workspace scope.
WITH RECURSIVE assets AS NOT MATERIALIZED (
    SELECT c.id, c.ci_type_id, c.parent_ci_id, c.name AS raw_name, c.cloud_resource_id,
           COALESCE(NULLIF(c.display_name, ''), c.name) AS name
    FROM cis c
    JOIN ci_types t ON t.id = c.ci_type_id AND (t.organization_id IS NULL OR t.organization_id = $1)
    WHERE c.organization_id = $1 AND c.deleted_at IS NULL
)
