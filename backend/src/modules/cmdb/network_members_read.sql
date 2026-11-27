-- Resolve observations through the current reader's CI and edge projections.
-- Keep this CTE inline so a single LB, service ingress, or account can restrict the scan.
effective_network_members AS NOT MATERIALIZED (
    SELECT m.*,coalesce(nullif(dst.display_name,''),dst.name) AS target_name,infra.id AS visible_infra,
      CASE WHEN m.resolution<>'resolved' THEN m.resolution
           WHEN dst.id IS NULL THEN 'target_missing'
           WHEN e.id IS NULL THEN 'edge_missing'
           ELSE 'resolved' END AS effective_resolution
    FROM ci_network_members m JOIN ci_network_lb_scans s ON s.lb_ci_id=m.lb_ci_id AND s.organization_id=$1
    JOIN cis lb ON lb.id=s.lb_ci_id AND lb.organization_id=$1 AND lb.deleted_at IS NULL
    LEFT JOIN cis dst ON dst.id=m.target_ci_id AND dst.organization_id=$1 AND dst.deleted_at IS NULL
      AND dst.lifecycle_state::text NOT IN ('retired','terminated')
    LEFT JOIN ci_instance_associations e ON e.id=m.edge_id AND e.organization_id=$1 AND e.src_ci_id=lb.id AND e.dst_ci_id=dst.id
      AND EXISTS(SELECT FROM ci_object_associations d JOIN ci_association_kinds k ON k.id=d.association_kind_id
          AND k.organization_id IS NULL AND k.name='registered_backend'
          WHERE d.id=e.object_association_id AND (d.organization_id IS NULL OR d.organization_id=$1)
              AND d.src_ci_type_id=lb.ci_type_id AND d.dst_ci_type_id=dst.ci_type_id)
    LEFT JOIN cis infra ON infra.id=m.infra_ci_id AND infra.organization_id=$1 AND infra.deleted_at IS NULL
      AND infra.lifecycle_state::text NOT IN ('retired','terminated')
    WHERE m.status<>'withdrawn'
)
