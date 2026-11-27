-- A restricted reader can run a shared dynamic group against the same filtered CI
-- relation as search and export. Unshared definitions stay outside that namespace.
CREATE VIEW cmdb_scoped.ci_dynamic_groups WITH (security_barrier=true) AS
 SELECT g.* FROM public.ci_dynamic_groups g
 WHERE g.organization_id=cmdb_scoped.env() AND EXISTS(
   SELECT FROM public.cmdb_saved_views v WHERE v.organization_id=g.organization_id
     AND (v.shared OR v.owner_id=cmdb_scoped.viewer()) AND v.params->>'by'='group' AND v.params->>'subject'=g.id::text);
-- A visible child may have an out-of-scope parent. Preserve the full CI record type
-- while redacting that foreign identifier even on raw detail and CSV responses.
DO $$
DECLARE cols text;
BEGIN
 SELECT string_agg(CASE WHEN a.attname='parent_ci_id'
    THEN 'CASE WHEN parent.id IS NOT NULL THEN c.parent_ci_id END AS parent_ci_id'
    ELSE format('c.%I',a.attname) END, ', ' ORDER BY a.attnum)
 INTO cols FROM pg_attribute a WHERE a.attrelid='public.cis'::regclass AND a.attnum>0 AND NOT a.attisdropped;
 EXECUTE 'CREATE OR REPLACE VIEW cmdb_scoped.cis WITH (security_barrier=true) AS SELECT '||cols||
   ' FROM public.cis c JOIN cmdb_scoped.visible_ci_ids v ON v.id=c.id LEFT JOIN cmdb_scoped.visible_ci_ids parent ON parent.id=c.parent_ci_id';
END $$;
