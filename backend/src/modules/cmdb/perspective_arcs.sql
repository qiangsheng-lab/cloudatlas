(
    -- Keep the stored endpoints on links. Only the traversal direction changes.
    SELECT channel, id, source_id AS prev, target_id AS next, false AS reversed, kind FROM links
    WHERE channel <> 'service' AND ($4 <> 'upstream' OR NOT directed)
    UNION ALL
    SELECT channel, id, target_id, source_id, true, kind FROM links
    WHERE channel <> 'service' AND ($4 <> 'downstream' OR NOT directed)
)
