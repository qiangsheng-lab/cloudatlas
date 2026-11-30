-- Upgrade name-based legacy ownership once. Preserve its cutover result for existing
-- bills and identify the inferred history explicitly; future writes use service IDs.
ALTER TABLE cost_centers ADD UNIQUE (organization_id,id);
ALTER TABLE business_capabilities ADD COLUMN service_id uuid,
    ADD FOREIGN KEY (organization_id,service_id) REFERENCES services(organization_id,id) DEFERRABLE INITIALLY DEFERRED,
    ADD UNIQUE(organization_id,service_id);

CREATE TABLE showback_assignments (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    revision bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
    organization_id uuid NOT NULL REFERENCES organizations ON DELETE CASCADE,
    service_id uuid NOT NULL,
    cost_center_id uuid,
    effective_from date NOT NULL,
    source text NOT NULL CHECK (source IN ('legacy_name_match','capability','manual')),
    source_capability_id uuid,
    created_by uuid,
    created_at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id,service_id) REFERENCES services(organization_id,id) DEFERRABLE INITIALLY DEFERRED,
    FOREIGN KEY (organization_id,cost_center_id) REFERENCES cost_centers(organization_id,id) DEFERRABLE INITIALLY DEFERRED
);
CREATE INDEX idx_showback_assignment_lookup ON showback_assignments (organization_id,service_id,effective_from DESC,revision DESC);
UPDATE business_capabilities b SET service_id=s.id FROM services s
WHERE (b.organization_id,b.name)=(s.organization_id,s.name) AND s.deleted_at IS NULL AND EXISTS (
    SELECT 1 FROM cost_centers cc WHERE (cc.organization_id,cc.id)=(b.organization_id,b.cost_center_id)
);
WITH first_bill AS (SELECT organization_id,min(date) AS first_day FROM expenses GROUP BY organization_id)
INSERT INTO showback_assignments (organization_id,service_id,cost_center_id,effective_from,source,source_capability_id)
SELECT b.organization_id,b.service_id,b.cost_center_id,least(current_date,coalesce(f.first_day,current_date)),'legacy_name_match',b.id
FROM business_capabilities b LEFT JOIN first_bill f ON f.organization_id=b.organization_id WHERE b.service_id IS NOT NULL;

CREATE FUNCTION showback_rule_at(org uuid, service uuid, bill_day date)
RETURNS SETOF showback_assignments LANGUAGE sql STABLE AS $$
    SELECT a.* FROM showback_assignments a
    WHERE a.organization_id=org AND a.service_id=service AND a.effective_from<=bill_day
    ORDER BY a.effective_from DESC,a.revision DESC LIMIT 1
$$;

CREATE TABLE showback_snapshots (
    organization_id uuid NOT NULL REFERENCES organizations ON DELETE CASCADE,
    month date NOT NULL CHECK (extract(day FROM month)=1),
    version integer NOT NULL CHECK (version>0),
    report jsonb NOT NULL,
    closed_by uuid NOT NULL,
    closed_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id,month,version)
);
-- Reopening is a separate event; the issued report and its metadata stay immutable.
CREATE TABLE showback_reopenings (
    organization_id uuid NOT NULL,
    month date NOT NULL,
    version integer NOT NULL,
    reopened_by uuid NOT NULL,
    reopened_at timestamptz NOT NULL DEFAULT now(),
    reason text NOT NULL CHECK (length(trim(reason))>0),
    PRIMARY KEY (organization_id,month,version),
    FOREIGN KEY (organization_id,month,version) REFERENCES showback_snapshots ON DELETE CASCADE
);
CREATE TABLE showback_adjustments (
    organization_id uuid NOT NULL REFERENCES organizations ON DELETE CASCADE,
    id uuid NOT NULL,
    posting_date date NOT NULL,
    amount numeric(18,6) NOT NULL CHECK(amount<>0),
    currency text NOT NULL CHECK(currency ~ '^[A-Z]{3}$'),
    cost_center_id uuid,
    reason text NOT NULL CHECK(length(trim(reason))>0),
    reference text NOT NULL CHECK(length(trim(reference))>0),
    related_month date CHECK(extract(day FROM related_month)=1 AND related_month<=posting_date),
    created_by uuid NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id,id),
    FOREIGN KEY (organization_id,cost_center_id) REFERENCES cost_centers(organization_id,id) DEFERRABLE INITIALLY DEFERRED
);
CREATE INDEX idx_showback_adjustment_period ON showback_adjustments (organization_id,posting_date);
