CREATE TABLE service_template_revisions (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id uuid NOT NULL REFERENCES organizations ON DELETE CASCADE,
    template_id uuid NOT NULL REFERENCES service_templates ON DELETE CASCADE,
    revision integer NOT NULL CHECK(revision>0),
    snapshot jsonb NOT NULL,
    published_by uuid REFERENCES users ON DELETE SET NULL,
    published_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE(template_id, revision), UNIQUE(organization_id,id)
);
CREATE TABLE service_deployment_revisions (
    deployment_id uuid PRIMARY KEY,
    organization_id uuid NOT NULL,
    revision_id uuid NOT NULL,
    applied_by uuid REFERENCES users ON DELETE SET NULL,
    applied_at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY(organization_id,deployment_id) REFERENCES services(organization_id,id) ON DELETE CASCADE,
    FOREIGN KEY(organization_id,revision_id) REFERENCES service_template_revisions(organization_id,id) ON DELETE CASCADE
);
CREATE TABLE service_template_applications (
    organization_id uuid NOT NULL REFERENCES organizations ON DELETE CASCADE,
    operation_id uuid NOT NULL,
    actor uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    request jsonb NOT NULL,response jsonb NOT NULL,created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY(organization_id,operation_id)
);
