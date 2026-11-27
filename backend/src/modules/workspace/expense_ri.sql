, counts AS (
 SELECT count(*) FILTER(WHERE resource_type::text='reserved_instance') ri_count,
 count(*) FILTER(WHERE resource_type::text='savings_plan') sp_count,
 count(*) FILTER(WHERE resource_type::text IN ('instance','rds_instance')) total_instances,
 coalesce(sum(cost) FILTER(WHERE resource_type::text IN ('instance','rds_instance')),0) on_demand_cost,
 coalesce(sum(cost) FILTER(WHERE resource_type::text IN ('reserved_instance','savings_plan')),0) commitment_cost FROM ledger
)
SELECT to_jsonb(c)||jsonb_build_object('coverage_pct',coalesce(round((ri_count+sp_count)*100.0/nullif(total_instances+ri_count+sp_count,0),2),0),'potential_savings',round(on_demand_cost*0.35,2)) FROM counts c
