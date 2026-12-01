authorized AS MATERIALIZED (SELECT DISTINCT deployment_id,edge_id FROM public.cmdb_authorized_routes($1)),
target_ci AS (
    SELECT id FROM assets WHERE id = $3
), walk(id,depth,guard) AS (
    SELECT id,0,NULL::uuid FROM target_ci
    UNION
    -- OFFSET 0 keeps this a parameterized frontier lookup on the edge endpoint.
    SELECT a.prev,w.depth+1,coalesce(w.guard,t.deployment_id) FROM walk w
    JOIN LATERAL (SELECT id,prev,kind FROM arcs WHERE next = w.id AND w.depth < $5 OFFSET 0) a ON true
    LEFT JOIN (SELECT DISTINCT deployment_id,edge_id FROM authorized) t ON a.kind='registered_backend' AND t.edge_id=a.id AND (w.guard IS NULL OR t.deployment_id=w.guard)
    WHERE a.kind<>'registered_backend' OR t.deployment_id IS NOT NULL
), reached AS (
    SELECT id,guard,min(depth) AS depth FROM walk GROUP BY id,guard
), roots AS (
    SELECT r.depth, l.source_id AS deployment_id, l.target_id AS root_id, l.id AS binding_id
    FROM reached r
    JOIN LATERAL (SELECT * FROM links WHERE channel = 'service' AND target_id = r.id OFFSET 0) l ON true
    WHERE r.guard IS NULL OR r.guard=l.source_id
), best_root AS (
    SELECT DISTINCT ON (deployment_id) *, count(*) OVER (PARTITION BY deployment_id) AS matched_roots
    FROM roots ORDER BY deployment_id, depth, root_id, binding_id
), deployed AS (
    SELECT b.*, d.subject_id AS service_id, s.name AS service_name, ad.display_name AS deployment_name,
           ca.id AS application_id, ca.name AS application_name, p.id AS product_id, p.name AS product_name,
           team.id AS team_id, team.name AS team_name, u.id AS owner_id, u.display_name AS owner_name,
           coalesce((SELECT CASE WHEN i.state='confirmed' AND u.id IS NULL THEN 'needs_review' ELSE i.state END FROM public.cmdb_ownership_items i WHERE i.deployment_id=d.id AND i.item='owner'),
               CASE WHEN u.id IS NULL THEN 'missing' ELSE 'registered' END) AS owner_state
    FROM best_root b JOIN local_deployments d ON d.id = b.deployment_id
    JOIN active_deployments ad ON ad.id = d.id
    LEFT JOIN subjects s ON s.id = d.subject_id
    LEFT JOIN environment e ON true
    LEFT JOIN workspace_catalog_services cs ON (cs.id,cs.workspace_id) = (s.id,e.workspace_id)
    LEFT JOIN workspace_applications ca ON (ca.id,ca.workspace_id) = (cs.application_id,e.workspace_id)
    LEFT JOIN workspace_products p ON (p.id,p.workspace_id) = (ca.product_id,e.workspace_id)
    LEFT JOIN workspace_teams team ON (team.id,team.workspace_id) = (cs.team_id,e.workspace_id)
    JOIN services sd ON sd.id = d.id
    LEFT JOIN organization_members om ON om.organization_id = $1 AND om.user_id = sd.owner_id
    LEFT JOIN users u ON u.id = om.user_id AND u.deleted_at IS NULL AND u.is_active
), grouped AS (
    SELECT d.*,
        CASE WHEN $6 = 'service' AND d.service_id IS NOT NULL THEN 'service' ELSE 'deployment' END AS kind,
        CASE WHEN $6 = 'service' THEN COALESCE(d.service_id,d.deployment_id) ELSE d.deployment_id END AS id,
        CASE WHEN $6 = 'service' THEN COALESCE(d.service_name,d.deployment_name) ELSE d.deployment_name END AS name
    FROM deployed d WHERE $8::uuid IS NULL OR d.service_id = $8
), ranked AS (
    SELECT g.*, count(*) OVER (PARTITION BY kind,id) AS deployment_count,
           row_number() OVER (PARTITION BY kind,id ORDER BY depth,deployment_id,root_id,binding_id) AS witness_rank,
           bool_or(strpos(lower(concat_ws(' ',name,deployment_name,service_name,application_name,product_name,team_name)), lower($9)) > 0)
               OVER (PARTITION BY kind,id) AS search_match
    FROM grouped g
), matches AS (
    SELECT * FROM ranked WHERE witness_rank = 1 AND search_match
       AND ($7 = 'all' OR ($7 = 'direct' AND depth = 0) OR ($7 = 'indirect' AND depth > 0))
), page_rows AS (
    SELECT * FROM matches ORDER BY depth, lower(name), kind, id LIMIT $10 OFFSET $11
), trail(item_kind, item, edge_channel, edge_id, ci, remaining, reversed,deployment_id) AS (
    -- Reconstruct just the selected page, choosing one reproducible shortest witness per result.
    SELECT kind, id, 'service'::text, binding_id, root_id, depth, false,deployment_id FROM page_rows
    UNION ALL
    SELECT t.item_kind, t.item, step.channel, step.id, step.next, t.remaining-1, step.reversed,t.deployment_id FROM trail t
    JOIN LATERAL (
        SELECT a.* FROM arcs a JOIN reached r ON r.id=a.next AND r.depth=t.remaining-1
        WHERE a.prev=t.ci AND (r.guard IS NULL OR r.guard=t.deployment_id)
        AND (a.kind<>'registered_backend' OR EXISTS(SELECT FROM authorized x WHERE x.edge_id=a.id AND x.deployment_id=t.deployment_id)) ORDER BY a.next, a.channel, a.id, a.reversed LIMIT 1
    ) step ON t.remaining > 0
), paths AS (
    SELECT t.item_kind,t.item,jsonb_agg(to_jsonb(l) || jsonb_build_object('reversed',t.reversed,'evidence',CASE WHEN l.channel='association' THEN (SELECT coalesce(jsonb_agg(to_jsonb(e)-'edge_id' ORDER BY e.source_key),'[]')
           FROM ci_relation_evidence e WHERE e.edge_id=l.id) ELSE '[]'::jsonb END) ORDER BY t.remaining DESC) AS steps
    FROM trail t
    JOIN LATERAL (SELECT * FROM links WHERE (channel,id)=(t.edge_channel,t.edge_id) OFFSET 0) l ON true
    GROUP BY t.item_kind,t.item
)
SELECT (SELECT count(*) FROM matches),
       jsonb_build_object('ci_id',target_ci.id,'summary',(SELECT jsonb_build_object(
           'services',count(DISTINCT service_id),'deployments',count(*),
           'unmapped_deployments',count(*) FILTER (WHERE service_id IS NULL)) FROM deployed),
           'items',COALESCE((SELECT jsonb_agg(jsonb_build_object(
               'kind',g.kind,'id',g.id,'name',g.name,'min_hops',g.depth,'deployment_count',g.deployment_count,
               'service_id',g.service_id,'service_name',g.service_name,'team_id',g.team_id,'team_name',g.team_name,
               'application_id',g.application_id,'application_name',g.application_name,'product_id',g.product_id,'product_name',g.product_name,
               'witness',jsonb_build_object('deployment_id',g.deployment_id,'deployment_name',g.deployment_name,'matched_roots',g.matched_roots,
                   'owner_id',g.owner_id,'owner_name',g.owner_name,'owner_state',g.owner_state,'steps',p.steps)) ORDER BY g.depth,lower(g.name),g.kind,g.id)
           FROM page_rows g JOIN paths p ON (p.item_kind,p.item)=(g.kind,g.id)), '[]'))
FROM target_ci
