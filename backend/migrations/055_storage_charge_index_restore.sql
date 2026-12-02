-- pg_restore creates expression indexes with an empty search path.
-- Qualify the application helper so an existing backup can rebuild this index.
CREATE OR REPLACE FUNCTION public.storage_contains_bucket_charge(items jsonb)
RETURNS boolean LANGUAGE sql IMMUTABLE STRICT AS $$
    SELECT EXISTS (
        SELECT FROM jsonb_array_elements(
            CASE WHEN jsonb_typeof(items) = 'array' THEN items ELSE '[]' END
        ) doc
        WHERE COALESCE(doc->>'line_resource_type', doc->>'resource_type') = 'bucket'
            OR doc->>'source' = 'ListSplitSummary'
            OR public.storage_is_bucket_service(COALESCE(
                doc->>'line_service', doc->>'product_code', doc->>'service_name'
            ))
    )
$$;
