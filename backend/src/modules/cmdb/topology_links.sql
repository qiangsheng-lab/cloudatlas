(
    SELECT 'association' AS channel, d.id::text AS relation, k.name::text AS kind,
           k.display_name::text AS label, k.is_directional AS directed,
           src.ci_type_id::text AS source, dst.ci_type_id::text AS target,
           a.id, src.id AS source_id, src.name AS source_name, dst.id AS target_id, dst.name AS target_name
    FROM ci_instance_associations a
    JOIN assets src ON src.id = a.src_ci_id
    JOIN assets dst ON dst.id = a.dst_ci_id
    JOIN ci_object_associations d ON d.id = a.object_association_id
        AND (d.organization_id IS NULL OR d.organization_id = $1)
        AND d.src_ci_type_id = src.ci_type_id AND d.dst_ci_type_id = dst.ci_type_id
    JOIN ci_association_kinds k ON k.id = d.association_kind_id
        AND (k.organization_id IS NULL OR k.organization_id = $1)
    WHERE a.organization_id = $1
    UNION ALL
    SELECT 'parent', 'parent', 'parent', 'Parent of', true, p.ci_type_id::text, c.ci_type_id::text,
           c.id, p.id, p.name, c.id, c.name
    FROM assets c JOIN assets p ON p.id = c.parent_ci_id
    UNION ALL
    SELECT 'service', COALESCE(m.role, ''), 'service', COALESCE(m.role, ''), true, 'services', c.ci_type_id::text,
           m.id, s.id, COALESCE(NULLIF(s.display_name, ''), s.name), c.id, c.name
    FROM services s JOIN service_cis m ON m.service_id = s.id JOIN assets c ON c.id = m.ci_id
    WHERE s.organization_id = $1 AND s.deleted_at IS NULL
)
