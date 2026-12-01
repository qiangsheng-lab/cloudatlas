INSERT INTO ci_network_members(lb_ci_id,member_key,group_id,group_kind,target_type,target_id,server_ip,port,weight,role,registration_status,health,
    bindings,target_ci_id,infra_ci_id,target_uid,resolution,status,forwarding,generation,run_id)
SELECT $1,x.member_key,x.group_id,x.group_kind,x.target_type,x.target_id,x.server_ip::inet,x.port,x.weight,x.role,x.registration_status,x.health,
    x.bindings,x.target_ci_id,x.infra_ci_id,x.target_uid,x.resolution,'confirmed',x.forwarding,$2,$3
FROM jsonb_to_recordset($4) x(member_key text,group_id text,group_kind text,target_type text,target_id text,server_ip text,port int,weight int,role text,
    registration_status text,health text,bindings jsonb,target_ci_id uuid,infra_ci_id uuid,target_uid text,resolution text,forwarding bool)
ON CONFLICT(lb_ci_id,member_key) DO UPDATE SET weight=excluded.weight, registration_status=excluded.registration_status,health=excluded.health,
    -- Merge an incomplete binding list by operational identity, preferring fresh attributes.
    bindings=CASE WHEN $5 THEN excluded.bindings ELSE (
        SELECT coalesce(jsonb_agg(b ORDER BY identity),'[]') FROM (
            SELECT DISTINCT ON (identity) identity,b FROM (
                SELECT jsonb_build_array(b->'kind',b->'listener_id',b->'listener_port',b->'protocol',b->'rule_id') identity,b,priority
                FROM (SELECT b,0 priority FROM jsonb_array_elements(excluded.bindings)b UNION ALL
                      SELECT b || '{"current":false}'::jsonb,1 FROM jsonb_array_elements(ci_network_members.bindings)b) input
            ) candidates ORDER BY identity,priority
        ) uniq
    ) END,
    target_ci_id=CASE WHEN excluded.resolution='identity_partial' THEN ci_network_members.target_ci_id ELSE excluded.target_ci_id END,
    target_uid=CASE WHEN excluded.resolution='identity_partial' THEN ci_network_members.target_uid ELSE excluded.target_uid END,
    infra_ci_id=excluded.infra_ci_id,resolution=excluded.resolution,
    edge_id=CASE WHEN excluded.target_ci_id IS NOT DISTINCT FROM ci_network_members.target_ci_id OR excluded.resolution='identity_partial' OR (NOT $5 AND excluded.target_ci_id IS NULL)
                 THEN ci_network_members.edge_id END,
    status='confirmed',forwarding=excluded.forwarding,generation=excluded.generation,run_id=excluded.run_id,confirmed_at=now()
