authorized AS MATERIALIZED (SELECT DISTINCT deployment_id,edge_id FROM public.cmdb_authorized_routes($1)),
selected_subject AS (
    SELECT * FROM subjects WHERE id = $3
), deployments AS (
    SELECT d.id FROM local_deployments d JOIN selected_subject s ON s.id = d.subject_id
), bindings AS (
    SELECT l.* FROM links l JOIN deployments d ON d.id = l.source_id WHERE l.channel = 'service'
), walk(id, depth, deployment_id) AS (
    -- UNION admits each CI once per depth, even through diamonds and cycles.
    SELECT target_id, 0, source_id FROM bindings
    UNION
    SELECT a.next, w.depth + 1,w.deployment_id FROM walk w JOIN arcs a ON a.prev = w.id WHERE w.depth < $5
     AND (a.kind<>'registered_backend' OR EXISTS(SELECT FROM authorized t WHERE t.deployment_id=w.deployment_id AND t.edge_id=a.id))
), reached AS (
    SELECT id, min(depth) AS depth FROM walk GROUP BY id
), followed AS (
    SELECT DISTINCT a.channel,a.id FROM walk r JOIN arcs a ON a.prev=r.id WHERE r.depth<$5
     AND (a.kind<>'registered_backend' OR EXISTS(SELECT FROM authorized t WHERE t.deployment_id=r.deployment_id AND t.edge_id=a.id))
), scope_links AS (
    SELECT * FROM bindings
    UNION ALL
    SELECT l.* FROM links l JOIN followed f USING (channel, id)
), type_counts AS (
    SELECT t.id, t.name, t.display_name, t.is_builtin, c.name AS classification, count(*) AS ci_count
    FROM reached r JOIN assets a USING (id) JOIN ci_types t ON t.id = a.ci_type_id
    LEFT JOIN ci_classifications c ON c.id = t.classification_id AND (c.organization_id IS NULL OR c.organization_id = $1)
    GROUP BY t.id, c.name
), groups AS (
    SELECT channel, relation, kind, label, directed, source, target, count(*) AS count FROM scope_links
    GROUP BY channel, relation, kind, label, directed, source, target
), matches AS (
    SELECT r.id, r.depth, a.name, a.ci_type_id, a.cloud_resource_id
    FROM reached r JOIN assets a USING (id)
    WHERE ($6::uuid IS NULL OR a.ci_type_id = $6)
      AND ($7 = 'all' OR ($7 = 'direct' AND r.depth = 0) OR ($7 = 'indirect' AND r.depth > 0))
      AND ($8 = '' OR strpos(lower(a.name), lower($8)) > 0 OR strpos(lower(a.raw_name), lower($8)) > 0
           OR strpos(lower(a.cloud_resource_id), lower($8)) > 0 OR strpos(r.id::text, lower($8)) > 0)
), page_ci AS (
    SELECT * FROM matches ORDER BY depth, lower(name), id LIMIT $9 OFFSET $10
), predecessor AS (
    -- Choose one reproducible witness on a shortest path; all edges remain in the overview.
    SELECT DISTINCT ON (child.deployment_id,child.id,child.depth) child.deployment_id,child.id,child.depth,a.prev,a.channel,a.id AS edge_id,a.reversed
    FROM walk child JOIN arcs a ON a.next=child.id JOIN walk parent ON parent.id=a.prev AND parent.deployment_id=child.deployment_id
    WHERE child.depth=parent.depth+1 AND (a.kind<>'registered_backend' OR EXISTS(SELECT FROM authorized t WHERE t.deployment_id=child.deployment_id AND t.edge_id=a.id))
    ORDER BY child.deployment_id,child.id,child.depth,a.prev,a.channel,a.id,a.reversed
), trail(item,id,depth,deployment_id) AS (
    SELECT p.id,p.id,p.depth,(SELECT w.deployment_id FROM walk w JOIN active_deployments d ON d.id=w.deployment_id
      WHERE w.id=p.id AND w.depth=p.depth ORDER BY d.display_name,w.deployment_id LIMIT 1) FROM page_ci p
    UNION ALL
    SELECT t.item,p.prev,t.depth-1,t.deployment_id FROM trail t JOIN predecessor p ON (p.id,p.deployment_id,p.depth)=(t.id,t.deployment_id,t.depth) WHERE t.depth>0
), proof AS (
    SELECT t.item, t.depth, to_jsonb(b) || jsonb_build_object('reversed', false) AS step
    FROM trail t JOIN bindings b ON b.target_id=t.id AND b.source_id=t.deployment_id WHERE t.depth = 0
    UNION ALL
    SELECT t.item, t.depth, to_jsonb(l) || jsonb_build_object('reversed', p.reversed, 'evidence', CASE WHEN l.channel='association' THEN (SELECT coalesce(jsonb_agg(to_jsonb(e)-'edge_id' ORDER BY e.source_key),'[]')
           FROM ci_relation_evidence e WHERE e.edge_id=l.id) ELSE '[]'::jsonb END)
    FROM trail t JOIN predecessor p ON (p.id,p.deployment_id,p.depth)=(t.id,t.deployment_id,t.depth) JOIN links l ON (l.channel, l.id) = (p.channel, p.edge_id)
    WHERE t.depth > 0
), paths AS (
    SELECT item, jsonb_agg(step ORDER BY depth) AS path FROM proof GROUP BY item
)
SELECT (SELECT count(*) FROM matches),
    jsonb_build_object(
        'subject', to_jsonb(s), 'services', (SELECT count(*) FROM deployments),
        'direct', (SELECT count(*) FROM reached WHERE depth = 0), 'total_cis', (SELECT count(*) FROM reached),
        'nodes', (SELECT COALESCE(jsonb_agg(to_jsonb(n) ORDER BY n.name, n.id), '[]') FROM type_counts n),
        'groups', (SELECT COALESCE(jsonb_agg(to_jsonb(g) ORDER BY g.count DESC, g.channel, g.source, g.target, g.relation), '[]') FROM groups g),
        'items', (SELECT COALESCE(jsonb_agg(to_jsonb(c) || jsonb_build_object('path', p.path) ORDER BY c.depth, lower(c.name), c.id), '[]')
                  FROM page_ci c JOIN paths p ON p.item = c.id)
    )
FROM selected_subject s
