# CloudAtlas User Guide

> **CloudAtlas** — Unified FinOps + CMDB Platform  
> Product baseline: PR #55 · Workspace access, service cost attribution and rightsizing

---

## Table of Contents

- [In-app Help Center and Data Flow](#in-app-help-center-and-data-flow)
1. [Introduction](#1-introduction)
2. [Getting Started](#2-getting-started)
   - [System Requirements](#21-system-requirements)
   - [Quick Start (Docker)](#22-quick-start-docker)
   - [First Login](#23-first-login)
3. [Core Concepts](#3-core-concepts)
4. [Organization & User Management](#4-organization--user-management)
   - [Roles & Permissions](#41-roles--permissions)
   - [Inviting Members](#42-inviting-members)
5. [Cloud Accounts](#5-cloud-accounts)
6. [Overview](#6-overview)
   - [Dashboard](#61-dashboard)
   - [Recommendations](#62-recommendations)
   - [Checklist](#63-checklist)
   - [AI Center](#64-ai-center)
7. [Cost Management](#7-cost-management)
   - [Cost Explorer](#71-cost-explorer)
   - [Cost Map](#72-cost-map)
   - [Showback](#73-showback)
   - [Budgets & Quotas](#74-budgets--quotas)
   - [Cost Comparison](#75-cost-comparison)
   - [Object Storage](#76-object-storage)
   - [BI Export](#77-bi-export)
8. [Resource Management](#8-resource-management)
   - [Resources](#81-resources)
   - [Pools](#82-pools)
   - [Shared Environments](#83-shared-environments)
   - [Resource Lifecycle](#84-resource-lifecycle)
   - [K8s Rightsizing](#85-k8s-rightsizing)
   - [Archive](#86-archive)
9. [Asset Inventory](#9-asset-inventory)
   - [Configuration Items](#91-configuration-items)
   - [Services](#92-services)
   - [Dynamic Groups](#93-dynamic-groups)
   - [Classifications](#94-classifications)
   - [Associations](#95-associations)
   - [Relationship Overview and CI Topology](#96-relationship-overview-and-ci-topology)
   - [Service Templates](#97-service-templates)
   - [CI Import](#98-ci-import)
   - [Inventory Stats](#99-inventory-stats)
   - [CMDB Audit Log](#910-cmdb-audit-log)
   - [External CMDB](#911-external-cmdb)
10. [Governance](#10-governance)
    - [Compliance](#101-compliance)
    - [Tagging Coverage](#102-tagging-coverage)
    - [Tagging Policies](#103-tagging-policies)
    - [Constraints](#104-constraints)
    - [Drift Detection](#105-drift-detection)
    - [Anomaly Detection](#106-anomaly-detection)
    - [Power Schedules](#107-power-schedules)
    - [Apply Rules](#108-apply-rules)
11. [Administration](#11-administration)
    - [Cloud Accounts](#111-cloud-accounts)
    - [Billing Import](#112-billing-import)
    - [Cost Centers](#113-cost-centers)
    - [Alerts](#114-alerts)
    - [Alert Events](#115-alert-events)
    - [Events](#116-events)
    - [Webhooks](#117-webhooks)
    - [Integrations](#118-integrations)
    - [Assignment Rules](#119-assignment-rules)
    - [Settings](#1110-settings)
12. [Language & Theme](#12-language--theme)
    - [Global Search & Copilot](#global-search--copilot)
    - [System Keyboard Shortcuts](#system-keyboard-shortcuts)
13. [API Reference](#13-api-reference)
14. [Troubleshooting](#14-troubleshooting)

---

## 1. Introduction

CloudAtlas is an open-source, self-hosted platform that unifies **FinOps cost management** with **CMDB asset tracking** in a single application. It is designed for engineering and finance teams that need a single source of truth for both cloud spending and infrastructure topology.

### Key capabilities

| Area | What CloudAtlas provides |
|---|---|
| **FinOps** | Multi-cloud billing ingestion (AWS, Alibaba), hierarchical cost pools, budget alerts, anomaly detection, 25+ optimization recommendation modules, cost comparison, S3 duplicate detection, showback/chargeback, BI exports |
| **CMDB** | Metadata-driven CI registry, three-tier relationship system, lifecycle tracking, compliance drift detection, topology visualization, service templates, bulk import, external CMDB connections |
| **AI** | Chat assistant grounded in your data, spend forecasting, anomaly explanations, RAG knowledge base with semantic search |
| **Governance** | RBAC with five built-in roles, tagging policies, spending constraints, drift detection, assignment rules, resource lifecycle automation, K8s rightsizing |
| **Automation** | Background cloud sync, power schedules, webhook event delivery, integrations (Slack, ...), CI auto-patching rules |
| **Simplicity** | Single PostgreSQL database, Docker-first deployment, fully bilingual UI (English / 中文), no Redis/Kafka/Elasticsearch required |

### Navigation

The CloudAtlas sidebar is organized into six groups:

| Group | Pages |
|---|---|
| **Overview** | Dashboard, Data Flow, Recommendations, Checklist, AI Center |
| **Cost Management** | Cost Explorer, Cost Map, Showback, Budgets & Quotas, Cost Comparison, Object Storage, BI Export |
| **Resource Management** | Resources, Pools, Shared Environments, Resource Lifecycle, K8s Rightsizing, Archive |
| **Asset Inventory** | Configuration Items, Services, Dynamic Groups, CI Types, Classifications, Associations, Relationship Overview, Service Templates, CI Topology, Field Templates, CI Import, Host Pool, Inventory Stats, External CMDB, CMDB Audit Log |
| **Governance** | Compliance, Tagging Coverage, Tagging Policies, Constraints, Drift Detection, Anomaly Detection, Power Schedules, Apply Rules |
| **Administration** | Cloud Accounts, Billing Import, Cost Centers, Alerts, Alert Events, Events, Webhooks, Integrations, Rules, Settings, Help Center |

Click a sidebar section heading to expand or collapse its pages. Overview and Cost Management start expanded; the section containing the current page also opens automatically. The active page is highlighted, and the header shows its section and page name. On smaller screens, use the **Menu** button to open the navigation drawer; choosing a page closes it.

The workspace selector shows the active workspace or standalone organization. Use it to switch between the workspaces and standalone organizations you can access. On management pages that show **Resource scope for this operation**, choose the organization that owns the data you want to manage.

The top-right header contains **Search**, notifications, the language switch, and the sun/moon theme toggle. Open Copilot from the blue button in the bottom-right corner of any workspace page. See [System Keyboard Shortcuts](#system-keyboard-shortcuts) for keyboard access.

---

## 2. Getting Started

### 2.1 System Requirements

| Component | Minimum |
|---|---|
| Docker | 24+ |
| Docker Compose | v2 plugin |
| RAM | 2 GB (4 GB recommended) |
| Disk | 10 GB |
| Ports | 3000 (frontend), 8080 (API) |

### 2.2 Quick Start (Docker)

```bash
# 1. Clone the repository
git clone <repo-url>
cd cloudatlas

# 2. Configure environment
cp .env.example .env
# Edit .env — change JWT_SECRET and ENCRYPTION_KEY at minimum

# 3. Start all services (PostgreSQL + migrations + API + frontend)
docker compose up

# 4. Open the platform
#   Frontend:   http://localhost:3000
#   API:        http://localhost:8080/api/v1
#   Swagger UI: http://localhost:8080/swagger-ui/
```

> **Development mode** (hot-reload):
> ```bash
> docker compose -f docker-compose.dev.yml up
> # or:
> make dev
> ```

### 2.3 First Login

The seed data creates a demo organization **Acme Corp** with three pre-configured accounts:

| Email | Password | Notes |
|---|---|---|
| `admin@acme.com` | `Password123!` | Admin User — org owner |
| `alice@acme.com` | `Password123!` | Alice Chen — member |
| `bob@acme.com` | `Password123!` | Bob Smith — member |

The seed also includes two mock cloud accounts with discovered resources, 30+ days of expenses, 13 cost pools, and recommendations — so every page has data to explore without connecting a real cloud.

After signing in, open **Dashboard** for your active scope. A linked workspace shows the **Workspace overview** of visible businesses and inventory. If you have an organization membership, **Costs and operations** opens its operational dashboard. The standalone organization dashboard shows:

- Month-to-date cloud spend and the number of resources billed this month (not total inventory)
- Daily spending over the last 30 days and a separate forecast panel
- Active recommendations count
- Top 5 spending resources
- Budget utilization across pools
- Anomaly alerts

---

### 2.4 Joining an invited workspace

Open the invitation link and sign in with the invited email address. CloudAtlas preserves the invitation destination across sign-in. Review the displayed account and click **Accept invitation** to join; opening the link alone does not accept it. The new workspace becomes active after acceptance. Ask the workspace administrator for a new link if the invitation has expired or been used, or if it was issued to a different account.

## 3. Core Concepts

| Concept | What it controls |
|---|---|
| **Workspace** | The scope selected in the console. It can span multiple organizations and cloud accounts, with a shared business directory and resource-specific access grants. |
| **Organization** | The scope for memberships, operational settings such as currency and exchange rates, and organization-level operations such as pool budgets. A standalone organization can be used directly from the workspace selector. |
| **Cloud account** | A provider connection associated with an organization. Discovery, billing import and account-level access are tracked for each connection. |
| **CI (configuration item)** | A tracked asset such as a VM, database, load balancer, Kubernetes cluster or workload. |
| **Expense** | A billed daily resource record. CloudAtlas matches provider resource IDs to CIs within the applicable organization and account scope. |
| **Logical service and deployment** | A logical service belongs to the business catalog. A deployment is an environment-specific instance that can link to CIs. |
| **Pool, budget and cost center** | Pools group resource spending and carry budgets. Cost centers report attributed costs for business units. |
| **Recommendation** | A finding that identifies an optimization opportunity. K8s rightsizing estimates potential monthly savings from workload metrics. |
| **Power schedule, shared environment and lifecycle policy** | Controls for scheduling inventory checks, booking shared environments, and defining TTL or idle behavior. |

Workspace membership opens the directory. Business topology, read-only collection status, and expense reporting each use their applicable grants. For example, you can see a cloud connection and its discovery status on **Data Flow** while its cost fields show **Expense read access required**. Ask a workspace access administrator for the cloud account's expense read access when you need to report on it.

Pages such as **Cost Explorer**, **Cost Map**, **Object Storage**, **Data Flow**, and **K8s Rightsizing** have workspace views. For organization-level settings and writes, choose the owning organization on pages that show **Resource scope for this operation**. For data with several currencies, first confirm the account, selected currency and date range on the report.

---

## 4. Organization & User Management

### 4.1 Roles & Permissions

Organization-level operations use the roles below. Workspace visibility additionally follows the resource grants described in [Core Concepts](#3-core-concepts).

| Role | Description |
|---|---|
| **Owner** | Full access. Can manage members, billing, CMDB, and platform settings. |
| **Admin** | Like Owner but cannot delete the organization or transfer ownership. |
| **FinOps** | View and manage expenses, pools, budgets, recommendations, and assignment rules. |
| **CMDB Editor** | Create and edit CI types, CI instances, associations, services, and compliance policies. |
| **Viewer** | Read-only access within the authorized scope. |

**Permission matrix summary:**

| Action | Owner | Admin | FinOps | CMDB Editor | Viewer |
|---|:-:|:-:|:-:|:-:|:-:|
| Manage organization settings | ✅ | ✅ | ❌ | ❌ | ❌ |
| Invite / remove members | ✅ | ✅ | ❌ | ❌ | ❌ |
| Manage cloud accounts | ✅ | ✅ | ✅ | ❌ | ❌ |
| Manage pools & budgets | ✅ | ✅ | ✅ | ❌ | ❌ |
| View expenses & recommendations | ✅ | ✅ | ✅ | ✅ | ✅ |
| Manage CI types & instances | ✅ | ✅ | ❌ | ✅ | ❌ |
| Manage compliance policies | ✅ | ✅ | ❌ | ✅ | ❌ |
| Read data within the authorized scope | ✅ | ✅ | ✅ | ✅ | ✅ |

### 4.2 Inviting Members

1. Go to **Settings → Members**.
2. Click **Invite Member**.
3. Enter the email address and choose a role.
4. The invitee receives an email with a link to join the organization.

> Only **Owner** and **Admin** roles can invite new members.

---

## 5. Cloud Accounts

Cloud accounts connect providers for resource discovery. Use **Billing Import** to ingest costs for supported connections such as AWS and Alibaba Cloud. Check the selected account and its latest discovery and billing jobs in [Data Flow](#in-app-help-center-and-data-flow). See [Cloud Accounts](#111-cloud-accounts) for setup.

---

## 6. Overview

### 6.1 Dashboard

On **Dashboard**, a linked workspace opens **Workspace overview**. Use **Costs and operations** to open the organization-level dashboard where available. From the operational dashboard, **Explore costs** opens Cost Explorer.

**Summary cards** (clickable — navigate to detail pages):

| Card | Shows |
|---|---|
| **Total Cost MTD** | Month-to-date cloud spend |
| **Resources** | Total tracked cloud resources count |
| **Active Recommendations** | Open optimization findings |
| **Pools** | Number of cost pools |

**Charts and panels:**

- **Spending overview** — daily spend over the last 30 days, with the period total
- **30-Day Forecast** — projected monthly spend with trend percentage; an empty state appears until enough data is available
- **Anomaly Alerts** — card highlighting detected cost anomalies
- **Top Resources** — the five highest-spending resources over the last 30 days
- **Pools Needing Attention** — pools exceeding 80% of their budget
- **Make your next move** — shortcuts to cloud account management and the asset inventory

### 6.2 Recommendations

CloudAtlas automatically analyzes your cloud resources and generates actionable cost-optimization recommendations.

#### Recommendation Types

**Idle / Abandoned resources**

| Type | Description | Typical savings |
|---|---|---|
| Abandoned instance | VM with < 5% CPU and < 10 MB/s network for 7+ days | Stop or terminate |
| Volumes not attached | EBS/disk volumes not mounted to any instance | Delete or snapshot |
| Obsolete IPs | Static/elastic IPs not attached to a resource | Release |
| Abandoned load balancer | LB with no healthy targets for 7+ days | Delete |
| Abandoned S3 buckets | Buckets with no GET/PUT activity in 30+ days | Lifecycle policy or delete |
| Instances for shutdown | Non-production instances running after business hours | Review the candidates before shutting down |

**Rightsizing**

| Type | Description |
|---|---|
| Instance rightsizing | Downsize overprovisioned VMs based on actual CPU/memory utilization |
| RDS rightsizing | Downsize overprovisioned database instances |
| Instance generation upgrade | Move to newer, more cost-efficient instance family |

**Storage optimization**

| Type | Description |
|---|---|
| Obsolete snapshots | Snapshots older than 30 days with no associated AMI |
| Obsolete snapshot chains | Chains of incremental snapshots that can be consolidated |
| S3 Intelligent-Tiering | Move infrequently accessed S3 objects to cheaper storage class |

**Security**

| Type | Description |
|---|---|
| Insecure security groups | Security groups with `0.0.0.0/0` ingress on sensitive ports |
| S3 public buckets | Buckets with public read or write ACL |
| Inactive IAM users | IAM users with no activity in 90+ days |

#### Acting on Recommendations

1. Go to **Recommendations** in the sidebar.
2. Filter by type, status, or estimated savings.
3. Click a recommendation to see:
   - Resource details and usage metrics
   - Estimated monthly savings
   - Recommended action with step-by-step instructions
4. Choose an action:
   - **Apply** — Mark as applied (CloudAtlas does not modify cloud resources directly; you apply changes in your cloud console)
   - **Dismiss** — Dismiss with a reason (e.g., "intentionally over-provisioned for peak traffic")
   - **Snooze** — Defer for N days

**Recommendation states:**

```
active → dismissed
active → applied
active → snoozed → active (after snooze expires)
applied → archived
dismissed → archived
```

#### Archived Recommendations

Recommendations that have been applied or dismissed are moved to the **Archive**. To review them:

1. Go to **Archive** in the sidebar.
2. Filter by type, date, or action taken.
3. Click **Restore** to move a recommendation back to active status if the issue recurs.

### 6.3 Checklist

The **Checklist** page is mission control for the recommendation engine itself — it shows which of the 25+ detection modules are enabled and lets you tune the engine to your environment.

**Summary cards:**

| Card | Shows |
|---|---|
| **Adoption Score** | Percentage of engine modules currently enabled |
| **Active Recommendations** | Open findings across all modules |
| **Dismissed Recommendations** | Findings you have dismissed |
| **Last Engine Run** | Timestamp and status (completed / running / failed / idle) of the latest run |

**Using the checklist:**

1. Browse the module table — each row shows the module key (e.g., `abandoned_volume`, `rightsizing_instance`, `insecure_security_group`), its threshold in days, and the engine state.
2. Toggle a module **on/off** to control whether that detection runs in future engine passes.
3. If the last run failed, the error banner shows the reason.

This is the right page to visit when the engine produces noisy findings you don't care about — disable the module rather than dismissing findings one by one.

### 6.4 AI Center

The **AI Center** centralizes CloudAtlas's optional AI features. AI features need a provider configured either per-organization in **Settings → AI Provider** (base URL, API key, models — no restart needed) or via the backend environment (`AI_ENABLED=true` + `OPENAI_API_KEY`); without either, the assistant falls back to deterministic local mode.

**Tabs:**

| Tab | Purpose |
|---|---|
| **Assistant** | Shortcut to the global Copilot chat panel (grounded in your cost and inventory data) |
| **Forecast** | AI-assisted spend forecast — historical 90-day total and projected next-14-day spend |
| **Anomalies** | Detected anomalies with direction (spike/dip), value, and z-score |
| **Notes** | Knowledge base: create notes, then search them **semantically** (embedding-based) or by keyword, with match scores |
| **Settings** | Toggle individual features: assistant, smart recommendations, forecast, anomaly detection, RAG |

> AI features are optional. The platform is fully functional without them, and your data is only sent to the LLM provider when a feature is explicitly enabled and used.

---

## 7. Cost Management

### 7.1 Cost Explorer

The **Cost Explorer** (sidebar: "Cost Explorer") is the primary tool for analyzing cloud spending across multiple dimensions.

**Analysis tabs:**

| Tab | What it shows |
|---|---|
| **Overview** | Cost totals, previous-period comparison, daily trend, expense breakdown and rows for the selected scope |
| **By Service** | Breakdown of provider bill lines by cloud service, such as EC2, RDS or ECS |
| **By Region** | Spend grouped by cloud region |
| **By Cloud** | Spend per cloud provider (AWS, Alibaba, etc.) |
| **By Pool** | Cost allocation across cost pools |
| **Trend** | Daily cost time-series with moving averages |
| **Top Resources** | Highest-spending individual resources |
| **Forecast** | Projected monthly spend based on current trajectory |
| **Anomalies** | Detected cost spikes with deviation scores |
| **RI Coverage** | AWS shared Linux EC2 runtime covered by RI/SP at public On-Demand rates, plus separate utilization and unused-commitment measures from complete CUR evidence |
| **By Tag** | Spend grouped by tag key-value pairs |

**Using filters**

1. Select **7d**, **30d**, **90d**, or **MTD**. To set your own range, open the date control, enter a start and end date, and apply. Press Escape or choose Cancel to leave the current range in place.
2. Set the cloud account, cloud service, region or resource type and use resource search to narrow the report. Remove a filter with its chip, or reset the filters together. In a linked workspace, **All Cloud Accounts** covers the accounts you can read in the selected reporting currency. When several currencies are available, use **Reporting currency** to view each currency separately. Selecting one account uses that account's reporting currency.
3. Read the overview, period comparison, charts and CSV export in that scope. Click a resource row to see cost history for its source account and resource ID.
4. To review recognized costs for an application, open the [service Cost view](#92-services). Cost Explorer **By Service** groups provider bill rows by cloud product. The CMDB service view attributes costs to linked configuration items.

A failed report shows an error. Check [Data Flow](#in-app-help-center-and-data-flow) for the selected account's latest import if the report has no rows.

### 7.2 Cost Map

The **Cost Map** provides four views of your cloud spend. In a linked workspace, **World Map**, **Treemap** and **Unit Economics** query expenses for cloud accounts you have permission to read. Select a cloud account to view its reporting currency, or choose a reporting currency when several are available across all permitted accounts. Use the date presets to apply the same period across these three views.

| Tab | What it shows |
|---|---|
| **World Map** | 2D map, cloud provider and region filters, region details, provider chart, and region breakdown |
| **Treemap** | Hierarchical spending breakdown by any dimension (cloud, service, region, pool, resource type); drill-down with breadcrumb navigation; clickable top-nodes table |
| **Unit Economics** | Per-resource-type metrics: count, total cost, daily average, cost per resource, % of total; bar chart and table |
| **Budget Matrix** | Actual spend against each budget in its calendar period and currency, with utilization and status. When the workspace has several eligible organizations, select the organization on this tab. |

In **World Map**, select a cloud provider and region to narrow the map, provider chart and region breakdown. Choose a map marker or a table row to open **Region details**, including the cost and resource count. Use the region filter or the table to distinguish nearby markers. Provider and region code together identify the location. Global charges, billing areas and unrecognized regions remain in the breakdown and total when they have no map point.

**Using the Treemap:**

1. Select a **primary dimension** (e.g., `service`) from the dropdown.
2. Optionally select a **secondary dimension** for nested breakdown.
3. Click a node in the treemap or the top-nodes table to drill down.
4. Use the breadcrumb to navigate back up.

### 7.3 Showback

Open **Showback** for a rolling 30-day view, or select a calendar month. The pool and cost-center views each reconcile to the report total. Multiple paths to the same center count once. Spend with conflicting centers stays unallocated.

In **Showback**, a finance manager can select a service and cost center and set the first billing date for the assignment. Service and cost-center IDs identify the relationship across renames. A later effective date moves subsequent expenses to the new center. At upgrade, a uniquely matching legacy service and capability retain their cutover attribution for existing bills. The assignment history labels this inferred baseline.

Close a completed month to issue a numbered snapshot of the report, applied rules and adjustments. Reopen with a reason to prepare a correction. Prior issued versions remain available in the month selector. To record a later refund, select its posting month, enter a negative adjustment and reference the original month and supporting document. Check that the refund has not already been included in the imported bill.

### 7.4 Budgets & Quotas

The **Budgets & Quotas** page consolidates pool budgets, alert rules, and spending quotas. In a workspace with several organizations, select the organization in **Resource scope for this operation** before reviewing or changing its budgets.

The matrix and both alert editors use the selected budget ID, original budget currency and inclusive calendar period. Monthly, quarterly and annual budgets start on their calendar boundary. The actual amount stops at the evaluation date. Crossing a configured threshold opens an alert episode. Repeated manual or scheduled evaluations of that breach share one event. Recovery closes the episode and a subsequent breach can open another.

A pool limit with a malformed legacy organization currency stays stored but has no budget total in the matrix. Set the organization currency to a three-letter code, then save the pool limit to activate it. Existing budgets with their own currency keep their original amounts and periods.

**Summary cards:**

| Card | Shows |
|---|---|
| **Total Budget** | Sum of all pool budgets |
| **Total Spend** | Current MTD spend across all pools |
| **Over Budget** | Number of pools exceeding their budget |
| **Warning** | Number of pools approaching their budget limit |

**Tabs:**

| Tab | Purpose |
|---|---|
| **Pool Budgets** | Budget vs. actual with progress bars for each pool; click to see details |
| **Alert Rules** | Create and manage budget alert rules with configurable thresholds (e.g., alert at 80%, 100%) |
| **Quotas** | Create and manage organization-level spending constraints (total expense limits, resource count limits) |

**Creating a budget alert rule:**

1. Go to the **Alert Rules** tab.
2. Click **Create Alert Rule**.
3. Select a pool and set threshold percentage.
4. Choose notification channel (email, webhook, or both).
5. Save.

**Evaluating alerts:**

Click **Evaluate Now** to trigger on-demand evaluation of all alert rules. Alert events are created when thresholds are crossed.

### 7.5 Cost Comparison

The **Cost Comparison** page lets you compare spending between two time periods.

**How to use:**

1. Select **Period A** date range (e.g., last month).
2. Select **Period B** date range (e.g., this month).
3. Choose a **Group By** dimension: service, region, cloud provider, or pool.
4. Review the results:
   - **Summary cards** — Period A total, Period B total, dollar and percentage change
   - **Side-by-side bar chart** — visual comparison per group
   - **Comparison table** — detailed breakdown with dollar delta and percentage delta per group
   - Items with >50% change are flagged with an alert indicator

### 7.6 Object Storage

Open **Cost Management → Object Storage** to browse supported buckets, their relationships, their billed costs, and duplication evidence. Set the account and date range first. For several visible account currencies, select **Reporting currency** to view that currency's cost rows.

Open a bucket to review **Asset and relationships**, **Cost and usage**, or **Opportunities**. Check the available evidence before acting on a duplicate finding. See the [Object Storage guide](object-storage.md) for inventory imports, billing reconciliation, and evidence levels.

### 7.7 BI Export

**BI Export** produces recurring CSV/JSON extracts of your CloudAtlas data for external BI tools (Tableau, Power BI, Metabase, or plain spreadsheets).

**Creating an export:**

1. Click **Create Export**.
2. Configure:
   - **Name** — e.g., `Monthly expenses → finance BI`
   - **Format** — CSV or JSON
   - **Scope** — `expenses`, `resources`, or `recommendations`
   - **Date range** — start/end dates (shown for the expenses scope)
3. Save.

**Running and downloading:**

1. Click **Run** on an export card to generate a fresh file.
2. Click **Download** to save it locally.
3. Expand the card to see the run history: status, row count, error message, and timestamp per run.

Exports are read-only snapshots — they never modify platform data.

---

## 8. Resource Management

### 8.1 Resources

The **Resources** page provides a unified view of all tracked cloud resources across all accounts.

**Browsing resources:**

1. Go to **Resources** in the sidebar.
2. Use the **search bar** to find resources by name or ID.
3. Filter by **resource type** (instance, volume, bucket, etc.) and **active/inactive** status.
4. The paginated table shows: Name/ID, Type, Region, Service, Pool, Total Cost, Last Month spend, and Status.

**Resource detail panel:**

Click any resource row to open the slide-out detail panel, which shows:

- **KPI cards** — total cost, last month spend, resource count metrics
- **Daily cost sparkline** — cost trend over time
- **Recommendations** — any open optimization findings for this resource
- **Tags** — editable tag list; click to add, edit, or remove tags inline

### 8.2 Pools

Pools are hierarchical cost buckets that let you allocate cloud spend to teams, projects, environments, or any logical grouping.

**Creating a pool:**

1. Go to **Pools** in the sidebar.
2. Click **Create Pool**.
3. Fill in:
   - **Name**: e.g., `Engineering / Backend`
   - **Parent**: Nest under an existing pool (optional)
   - **Owner**: Member responsible for this pool's budget
   - **Type**: Pool classification (optional)
4. Save.

**Pool tree example:**
```
Acme Corp (root)
├── Engineering
│   ├── Backend Team    ← $8,200/mo
│   └── Frontend Team   ← $3,100/mo
├── Data Platform       ← $6,500/mo
└── Shared Services     ← $2,200/mo
```

**Pool detail panel:**

Click a pool to open the detail panel with:

- **Expense trend chart** — daily spend over time with forecast
- **Budget utilisation bar** — current MTD spend vs. configured budget
- **Projected monthly spend** — based on current trajectory
- **Top resources** — highest-spending resources within the pool
- **Move pool** — reparent the pool under a different parent (with cycle prevention)

Resources are assigned to pools either:
- **Manually**: Edit a resource and select a pool.
- **Automatically**: Via [Assignment Rules](#119-assignment-rules).

### 8.3 Shared Environments

**Shared Environments** provides a booking system for shared cloud environments (e.g., staging, QA) to prevent conflicting deployments.

**Summary cards:**

| Card | Shows |
|---|---|
| **Total** | Total number of shared environments |
| **Available** | Environments currently available for booking |
| **Booked** | Environments currently in use |

**Environment statuses:**

| Status | Meaning |
|---|---|
| `available` | Ready to be booked |
| `booked` | Currently allocated to a user/team |
| `maintenance` | Temporarily unavailable |
| `archived` | Retired from use |

**Creating an environment:**

1. Click **New Environment**.
2. Enter a name and configure auto-release settings.
3. Save.

**Booking an environment:**

1. Find an **available** environment card.
2. Click **Book**.
3. Enter start time, end time, and notes.
4. Confirm. A countdown timer shows remaining booking time.
5. Click **Release** to free the environment early when done.

### 8.4 Resource Lifecycle

The **Resource Lifecycle** page automates TTL, idle-shutdown, and cleanup policies for cloud resources.

**Summary cards:**

| Card | Shows |
|---|---|
| **Total Policies** | Number of lifecycle policies defined |
| **Active** | Currently enabled policies |
| **Lifecycle Events** | Total events triggered |

**Tabs:**

| Tab | Purpose |
|---|---|
| **Policies** | Create and manage lifecycle policies; run/evaluate on demand |
| **Event Log** | History of all lifecycle actions (flagged, notified, decommissioned, stopped) |

**Creating a lifecycle policy:**

1. Click **Create Policy**.
2. Choose a **type**:
   - **TTL** — flag/stop/decommission resources older than N days
   - **Idle Shutdown** — flag/stop resources with no activity for N days
3. Set the **threshold** (days) and **action** (flag, notify, stop, decommission).
4. Toggle **Active** and save.

**Evaluating a policy:**

Click **Evaluate** on any policy to immediately scan matching resources and generate lifecycle events.

### 8.5 K8s Rightsizing

Open **Resource Management → K8s Rightsizing** for CPU and memory recommendations based on collected Kubernetes metrics. The workspace view includes clusters covered by account expense read access and eligible clusters registered without a cloud account in an accessible organization.

1. Filter by **cluster** and **namespace**. The workload card shows how many workloads have enough data for an assessment.
2. Use **Summary** for cluster cards and the top namespaces by estimated potential savings. Use **Table** to inspect each workload's requests, recommendations, measured usage and estimated savings.
3. Read each estimate in the cluster's owning organization currency. If the selection spans several currencies, the page shows a separate total for each currency.
4. **Pending assessment** means more CPU and memory samples are needed. **Pending conversion** means a workload has a monetary estimate but needs the owning organization's rate from USD to its configured currency. Partial totals are labeled as converted amounts. A user with permission to edit rates can open **Administration → Settings → Exchange Rates** for that organization, select **Save Rates**, then refresh Rightsizing.

If the cluster shows a Pod metrics status, check it together with the last collection time. A forbidden response indicates missing Kubernetes RBAC for the configured credential. An unauthorized response calls for checking the credential. A missing or unavailable Metrics API calls for checking metrics-server, connectivity and API registration. An empty result calls for checking whether the target Pods have a sample. A recent successful check can coexist with workloads that still have insufficient observations. The [Alibaba Cloud permissions guide](aliyun-account-permissions.md#ack-的授权与指标) includes read-only collection roles and commands for checking them.

Use Rightsizing to assess potential savings. Use the [service Cost view](#92-services) to inspect allocations from imported ACK management and ECS worker charges.

### 8.6 Archive

The **Archive** page stores dismissed recommendations and historical alert events.

**Summary cards:**

| Card | Shows |
|---|---|
| **Archived Recommendations** | Count with total deferred savings |
| **Alert Events** | Historical alert trigger count |
| **Reactivatable** | Recommendations that can be restored |

**Tabs:**

| Tab | Purpose |
|---|---|
| **Archived Recommendations** | Browse dismissed/applied recommendations; click **Restore** to reactivate |
| **Alert History** | Browse all alert trigger events with timestamp, cost, and message |

---

## 9. Asset Inventory

The CloudAtlas CMDB (Configuration Management Database) provides a metadata-driven, three-tier association system for tracking all your infrastructure assets.

### 9.1 Configuration Items

#### CI Types

CI Types define the schema for configuration items. CloudAtlas ships with 10 built-in types:

| CI Type | Description |
|---|---|
| `cloud_instance` | Virtual machine (EC2/ECS) |
| `cloud_rds` | Managed relational database |
| `cloud_volume` | Block storage (EBS/Cloud Disk) |
| `cloud_snapshot` | Volume snapshot |
| `cloud_bucket` | Object storage bucket (S3/OSS) |
| `cloud_lb` | Application/network load balancer |
| `cloud_ip` | Static public IP address |
| `reserved_instance` | Cloud reserved compute commitment |
| `savings_plan` | Flexible spend commitment (AWS) |
| `on_prem_server` | Physical/virtual on-premise server |

You can create **custom CI types** for any asset class specific to your organization (e.g., `data_pipeline`, `saas_account`, `network_device`).

**Creating a custom CI type:**

1. Go to **Configuration Items** in the sidebar, then the **CI Types** section.
2. Click **New CI Type**.
3. Fill in:
   - **Name**: Machine-readable identifier (e.g., `data_pipeline`)
   - **Label**: Display name (e.g., `Data Pipeline`)
   - **Icon**: Choose an icon
   - **Classification**: Logical grouping (e.g., `Compute`, `Storage`, `Network`)
4. Add **attributes** to define the schema:
   - Attribute name, label, data type (`string`, `integer`, `boolean`, `datetime`, `json`, `enum`)
   - Mark as required or optional
   - For enum types, define allowed values
5. Save.

#### Configuration Items (CIs)

A CI is a single instance of a CI type — for example, a specific VM named `web-prod-01`.

**Viewing CIs:**

1. Go to **Configuration Items** in the sidebar.
2. Use the **CI Type** filter to narrow the list.
3. Search by name, tag, or metadata field.
4. Click a CI to open the detail drawer, which shows:
   - Basic info (name, type, cloud account, region, lifecycle state)
   - Tags and custom metadata
   - Associated expenses (linked cost data)
   - Associations (upstream and downstream relationships)
   - Change history (audit trail of all modifications)

**Lifecycle states:**

| State | Meaning |
|---|---|
| `provisioning` | Resource is being created |
| `active` | Resource is running and in use |
| `maintenance` | Temporarily taken offline for maintenance |
| `decommissioning` | Scheduled for removal |
| `decommissioned` | Logically removed, may still exist in the cloud |
| `retired` | Fully retired |
| `failed` | Provisioning or runtime failure |

Lifecycle transitions are recorded in the CI audit log with timestamp, actor, and reason.

**Creating a CI manually:**

1. Click **+ Create CI** from the CMDB page.
2. Select the CI type.
3. Fill in the required attributes.
4. Add tags (key-value pairs for cost allocation and filtering).
5. Save.

> Most CIs are created automatically during cloud account sync. Manual creation is useful for on-premises assets or SaaS tools not directly tracked by cloud billing.

### 9.2 Services

In a linked workspace, open **Asset Inventory → Services** to find a business, application, or logical service. Select a service to inspect its deployments and CI dependencies. **Manage catalog** opens the organization-backed catalog. **Browse dependency topology** opens the topology for users with operation access. After selecting a product in the directory, **View product dependencies** opens its configured forwarding view. Select the owning organization when the console asks for an operation scope.

When a service has an **Internal gateway path**, select a segment to check its entry point and evidence. A declared cross-region route can show the source service, source gateway, destination gateway and target service in sequence. The forwarding segment shows both bound entry points and the recorded evidence. The diagram can identify the destination region even when the target deployment or a request trace has yet to be recorded.

Open a service or deployment in the management topology and choose **Cost**. The deployment detail panel also shows its cost summary. For a standalone organization, open **New Service** on the Services list, enter the details, then click **Create Service**. Open the service and use **Add CI** to link an asset. For either operating mode, check the service or deployment's CI list before interpreting its cost.

#### Reading the service cost panel

Check the date range and currency shown on the panel. **Attributed service cost** combines three components for the bound CIs:

| Component | What contributes |
|---|---|
| **Direct charges** | Recognized daily expense rows matched by resource identity within the owning organization and account. |
| **Amortized prepaid cost** | Alibaba Cloud subscription cost recognized over the relevant service period. The official monthly instance amortization report takes precedence. A verified paid order can supply the service period when it matches the billing receipt's amount and currency. |
| **Allocated ACK cost** | A share of matched daily Alibaba Cloud ACK management and ECS worker charges. CPU and memory requests receive equal weight. The allocator uses the workload's measured usage for the same day when usable requests are unavailable. Idle capacity and ambiguous or unsupported allocations stay unassigned. A workload's already billed charge takes precedence over a duplicate allocation. |

Use **Directly billed amount for this period** to reconcile charges against the provider bill. Compare it with the attributed total to see the effect of recognizing prepaid cost over time or allocating shared ACK charges. **No entries** means the report found no matching contribution for that line.

If the **Cost** tab reports incomplete coverage, check the CI bindings and source accounts first. Run [Billing Import](#112-billing-import) for the affected Alibaba Cloud account to refresh available amortization evidence. **Prepaid resources need verified amortization data** points to missing service-period evidence. **ACK workloads have no allocated cluster charges** points to a gap in eligible bills, workload requests or same-day usage, CI linkage, or matching cluster and ECS identities. Check the source account's discovery and billing jobs in [Data Flow](#in-app-help-center-and-data-flow). The [Alibaba Cloud permissions guide](aliyun-account-permissions.md) covers the actions used to collect this evidence.

### 9.3 Dynamic Groups

Dynamic groups are saved filters that automatically include CIs matching defined conditions. Unlike static services, membership is evaluated live on every query.

**Example use cases:**
- "All production EC2 instances in us-east-1"
- "All RDS instances with no backup tag"
- "All CIs owned by the platform team"

**Creating a dynamic group:**

1. Go to **Dynamic Groups** in the sidebar.
2. Click **New Group**.
3. Build conditions using the condition editor:
   - CI type, tag value, attribute value, lifecycle state, region, cloud account
   - Combine conditions with AND / OR logic
4. Click **Execute** to preview matching CIs before saving.
5. Save.

### 9.4 Classifications

**Classifications** group CI types into logical categories for organizational purposes.

**Built-in classifications:**

| Classification | Description |
|---|---|
| `cloud_compute` | Virtual machines and containers |
| `cloud_storage` | Disks, snapshots, object storage |
| `cloud_network` | Load balancers and IP addresses |
| `cloud_commitment` | Reserved instances and savings plans |
| `cloud_database` | Managed database services |
| `on_premise` | Physical and virtual on-prem assets |

**Managing classifications:**

1. Go to **Classifications** in the sidebar.
2. Create new classifications with a name, display name, description, icon (emoji), and sort order.
3. Edit existing classifications (built-in ones are read-only).
4. Each classification shows the count of CI types assigned to it.

### 9.5 Associations

Associations describe relationships between CIs using a three-tier model:

```
Association Kind  (vocabulary: "depends_on", "runs_on")
  └── Type Mapping  (schema rule: ec2_instance → ebs_volume allowed)
        └── Instance Association  (actual link: web-01 → vol-abc123)
```

**Tabs on the Associations page:**

| Tab | Purpose |
|---|---|
| **Association Kinds** | Define relationship types (e.g., "depends_on", "runs_on", "connects_to"); set as directional or bidirectional |
| **Type Mappings** | Define valid source-type → kind → destination-type connections with cardinality (one_to_one, one_to_many, many_to_many) |

**Built-in association kinds:**

| Kind | Description |
|---|---|
| `belong_to` | CI belongs to a parent CI |
| `run_on` | CI runs on another CI |
| `backed_by` | CI is backed by a storage CI |
| `connects_to` | Network connection between CIs (bidirectional) |
| `contains` | CI contains sub-CIs |
| `managed_by` | CI is managed by a service or team |

**Linking two CIs:**

1. Open a CI detail drawer.
2. Click **+ Link CI** in the Associations section.
3. Select the association kind.
4. Search for and select the target CI.
5. Save.

**Impact analysis:**

From any CI, click **Impact Analysis** to see all CIs that depend on it (downstream) or that it depends on (upstream), using BFS traversal with configurable depth. This is invaluable for change impact assessment.

### 9.6 Relationship Overview and CI Topology

In a linked workspace, open **Relationship Overview** to filter recorded connections by business, logical service, environment, or source account. Use the available management links to inspect the CI model or work in an organization scope.

Open **CI Topology** to inspect instance relationships. Choose the organization under **Resource scope for this operation** if asked, then select a starting CI. Filter its two-dimensional relationship graph by relationship type and select a CI or connection for details. Switch to **Relationship list** for tabular evidence or **Hierarchy tree** for parent-child relationships. For application deployments, start from **Services**.

### 9.7 Service Templates

**Service Templates** define standard service topologies as reusable CI type blueprints.

**Creating a template:**

1. Go to **Service Templates** in the sidebar.
2. Click **New Template**.
3. Enter a name, service type, and description.
4. Add CI type items to the template:
   - Select a CI type
   - Define its **role** in the service (e.g., "web", "database", "cache")
   - Set **min/max count** constraints
   - Mark as **required** or optional
5. Save.

**Using templates:**

Templates serve as blueprints when creating new services — the template defines which CI types should be included and their roles, ensuring consistency across similar services. To compare expected listeners with evidence from a Linux host, use the [signed process inventory guide](cmdb-process-inventory.md).

### 9.8 CI Import

**CI Import** allows bulk-importing configuration items into the CMDB using CSV data.

1. Select the target CI type and download its CSV template. The importer accepts up to 1,000 rows per file.
2. For repeat imports, supply a stable `source_id` column and enter the same **CSV source name** each time. A CloudAtlas `ci_id`, an account/resource ID pair or a complete model unique key can identify an existing CI.
3. Choose whether to skip or update existing CIs and upload the file. A name-only candidate or conflicting stable matches go to identity review. Inspect the row results and follow the review link.
4. In **External CMDB → Identity review**, compare the source observation and candidate accounts. Link to an existing CI, create a separate CI when permitted, or ignore the observation. Record a reason. The decisions appear in the review history.

### 9.9 Inventory Stats

The **Inventory Stats** page provides a high-level overview dashboard for the CMDB.

**Summary cards:**

| Card | Shows |
|---|---|
| **Total CIs** | Total configuration items in the CMDB |
| **Total Services** | Number of defined services |
| **Changes (7 days)** | CI modifications in the last week |
| **Open Drift** | Configuration drift violations |

**Charts and panels:**

- **Compliance overview** — progress bar showing overall compliance percentage
- **Lifecycle distribution** — bar chart showing CI count per lifecycle state
- **CI type distribution** — horizontal bar chart of CIs per type
- **Recent activity** — audit table of latest CI changes (auto-refreshes every 60 seconds)

This is a read-only monitoring page — ideal for checking CMDB health at a glance.

### 9.10 CMDB Audit Log

The **CMDB Audit Log** records every create, update, and delete operation on CIs, associations, and CI types.

**Using the audit log:**

1. Go to **CMDB Audit Log** in the sidebar (under Asset Inventory).
2. Filter by **operation type**: create, update, delete, drift, compliance_check, bulk_import.
3. Search by **CI name**.
4. The paginated table shows: CI Name, CI Type, Operation (color-coded badge), User, Timestamp.
5. **Expand** any row to see field-level change diffs (before → after values).

### 9.11 External CMDB

**External CMDB** connects CloudAtlas to CMDB systems you already run, so discovered cloud CIs can be reconciled with an existing source of truth.

**Adding a connection:**

1. Click **New Connection**.
2. Fill in:
   - **Name** — a friendly label
   - **Provider** — `servicenow`, `rest`, or `jira`
   - **Config** — provider-specific JSON (endpoint, credentials, mapping), validated on save
3. Save.

**Pulling and reconciling records**

Preview a pull with **Dry run**, then use **Sync now**. Remote object identifiers are scoped to the connection and CI type. When the remote inventory provides the CloudAtlas cloud-account UUID and a native resource identifier, map both via `field_mapping.cloud_account_id` and `field_mapping.cloud_resource_id`. Otherwise, configure model unique attributes or review a potential match. Legacy identifiers without established source ownership require review. Inspect pending records in **Identity review** and choose the candidate by its stable identifiers.

Under **Field authority by CI type**, select the source for a managed field. The default policy preserves manual corrections across refreshes. Explicitly assigning an external or named CSV source lets that source supply the effective value on its next import. Both the incoming observation and the stored value remain inspectable. Authorized CMDB managers can open **Source evidence and field ownership** in a CI's details to see observations, effective field sources and decision history.

| Provider | Typical use |
|---|---|
| `servicenow` | Sync with a ServiceNow CMDB table |
| `rest` | Any custom REST-based inventory API |
| `jira` | Asset records tracked as Jira issues |

---

## 10. Governance

### 10.1 Compliance

**Compliance policies** define a desired baseline state for CIs and detect drift from that baseline.

**Creating a compliance policy:**

1. Go to **Compliance** in the sidebar.
2. Click **New Policy**.
3. Configure:
   - **Name** and description
   - **Target CI type** (policy applies to all CIs of this type)
   - **Rules** — required attributes, required tags, allowed lifecycle states, etc.
4. Save.

**Running a compliance check:**

1. Open a policy.
2. Click **Run Check**.
3. CloudAtlas evaluates all matching CIs against the policy rules.
4. Results show: compliant count, non-compliant count, and details of each violation.

**Compliance result statuses:**

| Status | Meaning |
|---|---|
| `compliant` | CI meets all policy rules |
| `non_compliant` | CI violates one or more rules |
| `pending` | Check has not yet run for this CI |

### 10.2 Tagging Coverage

Tags are key-value pairs on cloud resources used for cost allocation, filtering, and governance. The **Tagging Coverage** page reports how well your resources comply with the rules defined in [Tagging Policies](#103-tagging-policies).

**Checking coverage:**

The Tagging Coverage page shows:
- **Coverage %** per CI type (% of resources with all required tags)
- **Violating resources** list — CIs missing required tags
- **Tag distribution** — how many resources have each tag value
- **Uncovered cost** — dollar amount of spend on non-compliant resources

### 10.3 Tagging Policies

Where Tagging Coverage is the *report*, **Tagging Policies** is where the *rules* live.

**Creating a policy:**

1. Go to **Tagging Policies** in the sidebar.
2. Click **New Policy**.
3. Configure:
   - **Name** and optional description
   - **Required tags** — comma-separated list (e.g., `env, team, owner`)
   - **Applies to** — comma-separated resource types, or leave empty for all resources
4. Save.

**Managing policies:**

- Policies are listed with their required-tag chips, scope, and active status.
- **Edit** or **Delete** from the row actions.
- Coverage numbers on the [Tagging Coverage](#102-tagging-coverage) page are computed against these policies.

### 10.4 Constraints

**Constraints** are organization-level guardrails evaluated by the scheduler — they complement pool budgets by watching aggregate behavior.

**Constraint types:**

| Type | Description |
|---|---|
| `anomaly` | Alert when a resource's daily cost spikes more than N standard deviations above its rolling 7-day average |
| `resource_count` | Alert when the number of resources of a type exceeds a limit |
| `total_expense` | Alert when the organization's total monthly spend exceeds a threshold |

**Evaluating constraints:**

Click **Evaluate Now** to run all active constraints on demand. Breaches generate events (visible under [Events](#116-events)), notify subscribed webhooks, and appear in anomaly detection when applicable.

### 10.5 Drift Detection

**Drift Detection** catches unauthorized or accidental configuration changes by comparing live CIs against captured baselines.

**Tabs:**

| Tab | Purpose |
|---|---|
| **Drift** | Detected drift records — CI, field path, old → new value diff, detected-at, and status (open / acknowledged) |
| **Baselines** | Captured snapshots — label, CI, JSON snapshot, capture time |

**Capturing a baseline:**

1. Go to the **Baselines** tab and click **Capture Baseline**.
2. Select the CI, optionally label the snapshot (e.g., `pre-migration`), and edit the JSON snapshot if needed.
3. Save.

**Working with drift:**

1. When a CI changes, re-checking against its baseline produces drift records with a red → green value diff.
2. Review each record and click **Acknowledge** once the change is confirmed intentional — acknowledged records stay for audit.

### 10.6 Anomaly Detection

The **Anomaly Detection** page detects unexpected cost spikes and manages constraint-based detection policies.

**Summary cards:**

| Card | Shows |
|---|---|
| **Total Anomalies** | Number of detected cost anomalies |
| **Cost Impact** | Total dollar impact of all anomalies |
| **Active Policies** | Number of active detection policies |

**Tabs:**

| Tab | Purpose |
|---|---|
| **Anomalies** | Bar chart of top deviations + table with resource name, cost, baseline, and z-score |
| **Policies** | Create and manage detection constraint policies |

**Policy types:** — see [Constraints](#104-constraints) for the three supported types (`anomaly`, `resource_count`, `total_expense`).

**Running detection:**

Click **Evaluate Now** to trigger on-demand evaluation of all active policies. New anomalies appear in the Anomalies tab.

### 10.7 Power Schedules

Power schedules preview active inventory for a planned start or stop. The preview records a count. Cloud resources retain their power state.

1. Open **Power Schedules** and select **New Schedule**.
2. Enter a name and timezone. You can filter by a tag such as `tag:env=dev` or a JSON filter such as `{"resource_type":"instance","tags":{"env":"dev"}}`. A blank filter includes all active resources in the selected organization.
3. Expand **Triggers** and select **Preview matches** for an existing trigger, or enter a five-field cron expression and select **Add Trigger**. For example, `0 20 * * 1-5` previews weekday inventory at 20:00 in the selected timezone.
4. Check **Last preview** for the match count or failure reason and **Next preview** for the next due time. Older timestamps without a recorded result show an unknown outcome.

### 10.8 Apply Rules

**Apply Rules** automatically patches CI attributes based on condition-matching rules, enabling bulk CI updates without manual editing.

**Creating a rule:**

1. Go to **Apply Rules** in the sidebar.
2. Click **Create Rule**.
3. Configure:
   - **CI type filter** — which CI types this rule applies to
   - **Priority** — evaluation order (lower = first)
   - **Active** toggle — enable/disable the rule
   - **Conditions** — add one or more match conditions (field / operator / value):
     - Example: `lifecycle_state = active`
     - Example: `region = us-east-1`
   - **Attributes to apply** — key-value pairs that will be set on matching CIs:
     - Example: `env = production`
4. Save.

**Running a rule:**

1. Click **Run** on any rule to execute it immediately.
2. The result banner shows: applied count, skipped count, and error count.
3. Matching CIs are updated with the defined attribute values.

**Managing rules:**

- **Edit** rules to change conditions or attributes.
- **Delete** rules that are no longer needed.
- Rules are evaluated in priority order; first match wins.

---

## 11. Administration

### 11.1 Cloud Accounts

Manage provider connections in **Cloud Accounts**. The connection supplies inventory to discovery. Eligible AWS and Alibaba Cloud connections also appear in **Billing Import**.

#### Connecting a Cloud Account

1. Navigate to **Cloud Accounts** in the sidebar.
2. Click **Add Account**.
3. Fill in the form:

   | Field | Description |
   |---|---|
   | **Name** | A friendly label, e.g. `Production AWS` |
   | **Provider** | Select the provider, such as AWS or Alibaba Cloud |
   | **Config** | Provider-specific config (account ID, region, etc.) |
   | **Credentials** | Access key / secret key (stored AES-256-GCM encrypted at rest) |

4. Use **Test Connection** where available to check that the provider accepts the credentials and responds to the configured probe.
5. Click **Save**. For Alibaba Cloud, check the separate discovery, billing, and ACK requirements in the [Alibaba Cloud permissions guide](aliyun-account-permissions.md).

**AWS example config:**
```json
{
  "account_id": "123456789012",
  "region": "us-east-1",
  "cur_bucket": "my-billing-bucket",
  "cur_prefix": "billing/"
}
```

**Mock provider configuration** (for testing through the API or a demo deployment):
```json
{
  "account_id": "000000000000",
  "region": "us-east-1"
}
```

#### Syncing Resources

To run discovery manually, open **Cloud Accounts**, select the account, and click **Sync**. Check the job status and any incomplete sources. Discovery updates resources and CIs. For cost data, run the separate billing import and check its job independently. **Data Flow** shows the latest outcome for each job type.

### 11.2 Billing Import

Open **Administration → Billing Import** to ingest billing for an eligible cloud connection.

1. Select the account and the number of days to import, from 1 to 90.
2. Click **Run Import** and inspect the job progress.
3. Check the result and the account's import history. **Data Flow** shows the latest billing job and expense date. For Alibaba Cloud prepaid costs, also check the amortized line and coverage messages in the service **Cost** panel after import.
4. Open **Cost Explorer** with the same account, currency and dates to inspect the billed rows. To refresh a service cost panel with Alibaba Cloud prepaid figures, run an import covering the relevant period with the necessary [account permissions](aliyun-account-permissions.md).

### 11.3 Cost Centers

**Cost Centers** manage a hierarchical cost allocation tree for attributing cloud spend to business units.

**Tree view:**

The page displays cost centers in a nested tree with indentation. Each row shows:

- Name and code
- Owner
- Month-to-date spend
- Action buttons: **+Child**, **Edit**, **Delete**

**Creating a cost center:**

1. Click **New Cost Center** (or **+Child** on an existing node to nest).
2. Fill in:
   - **Name**: e.g., `Engineering`
   - **Code**: e.g., `ENG`
   - **Parent**: Select parent cost center (optional for top-level)
   - **Owner**: Responsible person
   - **Description**: Purpose of this cost center
3. Save.

Use [Showback](#73-showback) to assign a service to a cost center from an effective billing date. A business capability can optionally link to a service by ID.

### 11.4 Alerts

The **Alerts** page manages budget alert rules and displays alert event history.

**Summary cards:**

| Card | Shows |
|---|---|
| **Total Rules** | Number of configured alert rules |
| **Active Rules** | Enabled alert rules |
| **Events (30d)** | Alert events triggered in the last 30 days |

**Managing alert rules:**

1. Click **Create Alert Rule**.
2. Select a **pool** to monitor.
3. Set the **threshold percentage** (e.g., 80% of budget).
4. Choose notification channel.
5. Save.

**Evaluating alerts:**

Click **Evaluate Now** to trigger on-demand evaluation. When a pool's MTD spend exceeds the configured threshold, an alert event is created and notifications are sent.

**Alert event history:**

The bottom section shows all triggered alert events with:
- Alert rule name
- Trigger time
- Current spend vs. threshold
- Notification status

### 11.5 Alert Events

**Alert Events** is the read-only history of fired budget alerts (the events that the [Alerts](#114-alerts) page produces).

**Using the page:**

1. Filter by type: **All / Absolute / Percentage**.
2. The table shows per event:
   - Alert type badge (absolute = dollar threshold, percentage = % of budget)
   - Threshold (formatted as $ or %)
   - Actual value at trigger time (red)
   - Message and status (Fired / Acknowledged)
   - Triggered timestamp

### 11.6 Events

The **Events** page is a unified, chronological activity feed of alert and webhook events.

**Using the feed:**

1. Filter by kind: **All / Alerts / Webhooks**.
2. Search by title.
3. Events are grouped by day into collapsible cards; each row shows a kind badge (alert = red, webhook = blue), title, raw JSON details, and time.

Use this page for a quick "what happened recently" check without hopping between Alerts and Webhooks.

### 11.7 Webhooks

Webhooks deliver real-time event notifications to external systems (Slack, PagerDuty, custom endpoints). The Webhooks page is also reachable from **Settings → Webhooks**.

**Creating a webhook:**

1. Go to **Webhooks** in the sidebar.
2. Click **Add Webhook**.
3. Configure:
   - **URL**: The HTTPS endpoint to receive events
   - **Events**: Choose which events to subscribe to
   - **Secret** (optional): HMAC signature secret for payload verification
4. Save and use **Send Test** to verify delivery.

**Supported event types:**

| Event | When it fires |
|---|---|
| `budget.exceeded` | A budget alert threshold is crossed |
| `recommendation.created` | A recommendation engine run completes |
| `anomaly.detected` | A constraint violation is detected |
| `resource.discovered` | A cloud account sync completes |

**Webhook payload format:**
```json
{
  "event": "budget.exceeded",
  "timestamp": "2026-05-29T14:32:00Z",
  "org_id": "a0000000-0000-0000-0000-000000000001",
  "data": {
    "message": "Pool 'Engineering' exceeded 80% of budget",
    "pool_name": "Engineering",
    "threshold_pct": 80
  }
}
```

Failed deliveries are retried up to 3 times by the background scheduler.

### 11.8 Integrations

**Integrations** manages third-party notification connections — the managed counterpart to raw webhooks.

**Adding an integration:**

1. Click a provider card (e.g., Slack) in the grid.
2. Fill in the provider-specific fields (token / key / secret — masked input).
3. Save.

**Managing integrations:**

- Each configured integration card shows its status (connected / error) and last-checked time.
- **Test** sends a verification delivery.
- The **active** toggle enables/disables the integration without deleting it.
- **Delete** removes it permanently.

The list of available providers is provided by the server and grows over time.

### 11.9 Assignment Rules

Assignment rules automatically route cloud resources to pools based on conditions, eliminating manual tagging work.

**Creating a rule:**

1. Go to **Rules** in the sidebar.
2. Click **Create Rule**.
3. Define conditions. Supported condition types:

   | Condition | Example |
   |---|---|
   | Tag equals | `env = prod` |
   | Tag contains | `team = platform*` |
   | Resource name matches | `name ~ ^web-` |
   | Cloud account | `account = Production AWS` |
   | Region | `region = us-east-1` |

4. Select the **target pool**.
5. Set **priority** (lower number = evaluated first).
6. Save.

Rules are evaluated in priority order on each sync. The first matching rule wins.

### 11.10 Settings

The **Settings** page provides organization management, member administration, and platform configuration.

**Sections:**

| Section | Purpose |
|---|---|
| **Organization** | Edit organization name, description, currency, and settings in the selected organization |
| **Exchange Rates** | Maintain static currency rates used by billing import and K8s rightsizing estimates for that organization |
| **AI Provider** | Configure the org's LLM endpoint: base URL (any OpenAI-compatible API — relay / vLLM / Ollama), API key (encrypted at rest, write-only), chat & embedding models, with a test-connection button. Falls back to server environment settings when not configured |
| **Members** | Invite, edit roles, and remove members |
| **Webhooks** | Configure webhook endpoints for event notifications (see [Webhooks](#117-webhooks)) |
| **Constraints** | Manage organization-level spending constraints (see [Constraints](#104-constraints)) |

#### Environment Variables

Copy `.env.example` to `.env` and configure these variables:

| Variable | Required | Description |
|---|:-:|---|
| `DATABASE_URL` | ✅ | PostgreSQL connection string, e.g. `postgres://user:pass@localhost/cloudatlas` |
| `JWT_SECRET` | ✅ | HMAC secret for JWT signing — minimum 32 characters, 64+ recommended for production |
| `ENCRYPTION_KEY` | ✅ | AES-256-GCM key for encrypting cloud credentials — 32 bytes, hex-encoded |
| `CORS_ALLOWED_ORIGINS` | ❌ | Comma-separated allowed origins (default covers `localhost:3000` and `localhost:5173`) |
| `APP_ENV` | ❌ | `development` / `staging` / `production` |
| `APP_PORT` | ❌ | API port (default `8080`) |
| `RUST_LOG` | ❌ | Log filter (default `info,cloudatlas=debug`) |
| `SCHEDULER_ENABLED` | ❌ | Enable the background job runner (default `true`) |
| `SCHEDULER_TICK_SECS` | ❌ | Scheduler tick interval in seconds (default `60`) |
| `CLOUD_MOCK_ENABLED` | ❌ | Set to `true` to enable the mock cloud provider (no real cloud access needed) |
| `RATE_LIMIT_MAX_REQUESTS` / `RATE_LIMIT_WINDOW_SECS` | ❌ | Per-IP rate limiting (default 120 requests / 60s) |
| `SMTP_HOST` / `SMTP_PORT` / `SMTP_USERNAME` / `SMTP_PASSWORD` / `SMTP_FROM` | ❌ | Email channel for webhook notifications |
| `AI_ENABLED` / `OPENAI_API_KEY` / `OPENAI_MODEL` / `OPENAI_EMBEDDING_MODEL` | ❌ | AI features; all disabled when the key is empty |
| `VITE_API_BASE_URL` | ❌ | Frontend build-time API base URL |

See [`.env.example`](../.env.example) for the complete annotated reference.

**Generating secure secrets:**
```bash
# JWT_SECRET (64-char random string)
openssl rand -base64 48

# ENCRYPTION_KEY (32 bytes hex-encoded)
openssl rand -hex 32
```

#### Production Hardening

Before deploying to production, complete these steps:

**Security**
- [ ] Rotate `JWT_SECRET` to a freshly generated 64+ character value
- [ ] Rotate `ENCRYPTION_KEY` and store in a secrets manager (AWS Secrets Manager, HashiCorp Vault, K8s Secrets)
- [ ] Place a TLS-terminating reverse proxy (nginx, Caddy, Traefik) in front of both services
- [ ] Enable rate limiting on `/api/v1/auth/*` endpoints
- [ ] Set `CORS_ALLOWED_ORIGINS` to your exact frontend domain (not `*`)

**Database**
- [ ] Enable automated `pg_dump` backups with offsite storage
- [ ] Configure PgBouncer connection pooling for high concurrency
- [ ] Set up a PostgreSQL read replica for analytics queries
- [ ] Tune autovacuum for high-churn tables (`expenses`, `audit_logs`, `ci_audit_logs`)

**Reliability**
- [ ] Configure Kubernetes liveness and readiness probes using `/health` and `/health/ready`
- [ ] Set resource limits on containers
- [ ] Configure log shipping to a centralized log aggregation system

---

## 12. Language & Theme

### Switching language

CloudAtlas ships with a full **English / 中文** translation of every page. To switch:

- Click the **EN / 中文** button in the top-right header.
- The choice is persisted per browser and applied instantly — no reload.
- The language switcher is also available on the **login** and **reset password** screens before you sign in.

### Switching theme

- CloudAtlas uses a slate-and-teal palette, with **light mode** as the default for browsers without a saved preference. Existing dark-mode preferences are preserved.
- Click the sun/moon button in the header to toggle **light / dark mode**. The same control is available on login and password-reset screens.
- The preference is saved in your browser and restored on reload. Cards, tables, forms, charts, and maps adapt to the selected theme.
- On narrow screens, wide tables scroll horizontally inside their own panels. Focus a scrollable table with **Tab** to use the keyboard, or scroll it with a trackpad or touch gesture.
- Focused controls have a visible outline, and the interface respects your system's reduced-motion preference.

### Global search & Copilot

- Click **Search** in the header, or press **⌘K / Ctrl+K**, to open global search. Quick navigation appears immediately. Search feature pages in English or Chinese; enter at least two characters to also search configuration items, resources, recommendations, services, and pools in the selected workspace. Use **↑ / ↓** to choose and **Enter** to open a result. Page navigation remains available when workspace search fails; use **Retry search** to retry the data request.
- Click the bottom-right **Open Copilot** button or press **⌘I / Ctrl+I**. On desktop, Copilot floats above the page. Drag its title to move it and its upper-left corner to resize it. Click the title for position and size controls or **Reset layout**. The browser remembers your preferred layout. Below 1024 px, Copilot opens as a bottom sheet.
- Minimize Copilot to keep working while a reply is generating. Reopen it to see the reply and your draft. Navigating to another page keeps the conversation and updates the context for your next question. Switching workspaces or signing out clears the active chat and draft.
- Copilot streams answers, offers page-aware suggestions and an optional page-context attachment, and supports stopping and copying replies. Press **Enter** in its message field to send. AI availability depends on your deployment configuration; see [AI Center](#64-ai-center).

### System keyboard shortcuts

These are CloudAtlas application shortcuts. Global search and Copilot shortcuts are available after signing in.

| Action | macOS | Windows / Linux | Context |
|---|---|---|---|
| Toggle global search | **⌘K** | **Ctrl+K** | Any authenticated page; focuses the search field on opening |
| Toggle Copilot | **⌘I** | **Ctrl+I** | Any authenticated page |
| Close an overlay | **Esc** | **Esc** | Global search, Copilot, mobile navigation, shared dialogs, and the workspace selector |
| Move focus forward / backward | **Tab / Shift+Tab** | **Tab / Shift+Tab** | Links, buttons, form fields, and scrollable tables |
| Choose a search result | **↑ / ↓** | **↑ / ↓** | Global search field; **Enter** opens the selected result |
| Activate a focused link or button | **Enter** | **Enter** | Includes opening the selected search result |
| Activate a focused button | **Space** | **Space** | Includes sidebar section toggles and theme/language controls |
| Send a Copilot message | **Enter** | **Enter** | Focus the message field; a non-empty message is required |
| Move or resize Copilot | **Arrow keys** | **Arrow keys** | Focus the title to move or the upper-left grip to resize in 16 px steps. Press Enter on either for clickable controls and **Reset layout** |
| Jump past navigation | **Tab**, then **Enter** | **Tab**, then **Enter** | From the start of the page, activate the revealed **Skip to content** link |

Global search, mobile navigation, and shared dialogs keep Tab focus inside the overlay while open and restore focus to the previously focused control when closed. The theme and language switches are buttons; they do not have dedicated global key combinations.

---

## 13. API Reference

CloudAtlas provides a fully documented REST API.

- **OpenAPI spec**: `GET http://localhost:8080/api-docs/openapi.json`
- **Swagger UI**: `http://localhost:8080/swagger-ui/`

All API requests to protected endpoints require a `Bearer` token in the `Authorization` header.

### Authentication flow

```bash
# 1. Login
TOKEN=$(curl -s -X POST http://localhost:8080/api/v1/auth/login \
  -H "Content-Type: application/json" \
  -d '{"email":"admin@acme.com","password":"Password123!"}' \
  | jq -r '.data.access_token')

# 2. Use the token
ORG="a0000000-0000-0000-0000-000000000001"

curl "http://localhost:8080/api/v1/organizations/$ORG" \
  -H "Authorization: Bearer $TOKEN"
```

### Key endpoints

| Area | Endpoint |
|---|---|
| **Auth** | `POST /api/v1/auth/login` · `POST /api/v1/auth/register` · `GET /api/v1/auth/me` |
| **Organizations** | `GET /api/v1/organizations/:id` · `GET /api/v1/organizations/:id/members` |
| **Cloud Accounts** | `GET /api/v1/orgs/:id/cloud-accounts` · `POST /api/v1/orgs/:id/cloud-accounts` |
| **Expenses** | `GET /api/v1/orgs/:id/expenses` · `GET /api/v1/orgs/:id/expenses/summary` |
| **Cost Map** | `GET /api/v1/workspaces/:id/expenses/region-expenses`, `/cost-map` and `/unit-economics` for authorized workspace expenses. A standalone organization provides the equivalent routes under `/api/v1/orgs/:id/expenses`. Budget Matrix uses `GET /api/v1/orgs/:id/pools/budget-matrix`. |
| **Showback** | `GET /api/v1/orgs/:id/showback` |
| **Pools** | `GET /api/v1/orgs/:id/pools` · `POST /api/v1/orgs/:id/pools` · `PUT /api/v1/orgs/:id/pools/:pid/move` |
| **Budget Matrix** | `GET /api/v1/orgs/:id/pools/budget-matrix` |
| **Recommendations** | `GET /api/v1/orgs/:id/recommendations` · `POST /api/v1/orgs/:id/recommendations/run` |
| **CMDB — CI Types** | `GET /api/v1/orgs/:id/ci-types` · `POST /api/v1/orgs/:id/ci-types` |
| **CMDB — CIs** | `GET /api/v1/orgs/:id/cis` · `POST /api/v1/orgs/:id/cis` · `PUT /api/v1/orgs/:id/cis/:cid` |
| **CMDB — Attributes** | `GET /api/v1/orgs/:id/ci-types/:tid/attributes` · `POST /api/v1/orgs/:id/ci-types/:tid/attributes` |
| **CMDB — Associations** | `GET /api/v1/orgs/:id/ci-association-kinds` · `GET /api/v1/orgs/:id/ci-object-associations` |
| **CMDB — Impact** | `GET /api/v1/orgs/:id/cis/:cid/impact?max_depth=3&direction=downstream` |
| **Services** | `GET /api/v1/orgs/:id/services` · `POST /api/v1/orgs/:id/services` |
| **Dynamic Groups** | `GET /api/v1/orgs/:id/dynamic-groups` · `POST /api/v1/orgs/:id/dynamic-groups` |
| **Compliance** | `GET /api/v1/orgs/:id/compliance-policies` · `POST /api/v1/orgs/:id/compliance/evaluate` |
| **Drift** | `GET /api/v1/orgs/:id/ci-drift` · `POST /api/v1/orgs/:id/ci-drift/:did/acknowledge` · `GET/POST /api/v1/orgs/:id/ci-baselines` |
| **External CMDB** | `GET/POST /api/v1/orgs/:id/external-cmdb` · `POST /api/v1/orgs/:id/cmdb/discovery` |
| **S3 Duplicates** | `GET /api/v1/orgs/:id/s3-duplicates` |
| **BI Export** | `GET/POST /api/v1/orgs/:id/bi-exports` · `POST /api/v1/orgs/:id/bi-exports/:bid/run` · `GET /api/v1/orgs/:id/bi-exports/:bid/download` |
| **Billing** | `POST /api/v1/orgs/:id/billing/import` · `GET /api/v1/orgs/:id/billing/history` |
| **AI** | `POST /api/v1/orgs/:id/ai/chat` · `POST /api/v1/orgs/:id/ai/forecast` · `POST /api/v1/orgs/:id/ai/anomalies` · `GET/PUT /api/v1/orgs/:id/ai/settings` |
| **Tagging** | `GET /api/v1/orgs/:id/tagging/coverage` · `GET/POST/PUT/DELETE /api/v1/orgs/:id/tagging-policies` |
| **Alerts** | `GET /api/v1/orgs/:id/alerts` · `POST /api/v1/orgs/:id/alerts/evaluate` · `GET /api/v1/orgs/:id/alert-events` |
| **Events** | `GET /api/v1/orgs/:id/events` |
| **Webhooks** | `GET /api/v1/orgs/:id/webhooks` · `POST /api/v1/orgs/:id/webhooks` |
| **Integrations** | `GET/POST /api/v1/orgs/:id/integrations` · `POST /api/v1/orgs/:id/integrations/:iid/test` |
| **Constraints** | `GET /api/v1/orgs/:id/constraints` · `POST /api/v1/orgs/:id/constraints/evaluate` |
| **Health** | `GET /health` · `GET /health/ready` |

For the full interactive reference, open the **Swagger UI** at `http://localhost:8080/swagger-ui/`.

---

## 14. Troubleshooting

### Cannot log in

- Verify the email and password. Seed admin: `admin@acme.com` / `Password123!`.
- Check that the API container is running: `docker compose ps`.
- Look at API logs: `docker compose logs cloudatlas-api`.

### Cloud account sync fails

- Click **Test Connection** to see whether the provider accepts the credentials for the connection probe.
- Inspect the discovery job details to see which source is incomplete or denied. Verify the read permissions for that source. For Alibaba Cloud, see [account permissions and validation](aliyun-account-permissions.md).
- If K8s metrics are missing, inspect the cluster's discovery result and Kubernetes access separately.

### No expenses showing

- Open **Billing Import** to confirm the selected account has an import covering the date range. Use **Data Flow** to compare the latest import and discovery jobs.
- Check account expense read access, the reporting currency, and the date range in **Cost Explorer**.
- For an AWS CUR import, verify the configured bucket and prefix. For a missing rate, update **Administration → Settings → Exchange Rates** for the owning organization and retry the import.
- If billed rows exist but the service **Cost** panel has incomplete coverage, check [service attribution and evidence](#92-services).

### Recommendations page is empty

- The recommendation engine runs automatically every 4 hours.
- To trigger immediately: go to **Recommendations** and click **Run Engine**, or call `POST /api/v1/orgs/:id/recommendations/run` via the API.
- The engine requires at least 7 days of expense data to generate most recommendation types.

### Anomaly detection not finding anomalies

- Ensure you have at least 7 days of expense data for the rolling baseline.
- Click **Evaluate Now** on the Anomaly Detection page to trigger on-demand evaluation.
- Check that anomaly detection constraint policies are created and active in the **Policies** tab.

### No alerts triggering

- Verify that pool budgets are configured in **Budgets & Quotas → Pool Budgets**.
- Check that alert rules exist in **Budgets & Quotas → Alert Rules**.
- Click **Evaluate Now** to trigger on-demand alert evaluation.
- Review alert event history in the **Archive → Alert History** tab.

### CMDB CI import failing

- Verify CSV format matches the expected columns (name, ci_type, region, tags, etc.).
- Check that the CI type specified in defaults or CSV exists in the system.
- Review per-row error details in the import result summary.
- Maximum batch size is 500 CIs per import.

### Shared environment booking conflicts

- Only one active booking per environment at a time.
- Check the environment status — it must be `available` to book.
- Auto-release settings will free the environment after the configured duration.
- Click **Release** to manually free a booked environment.

### Database migration fails

Back up the database before upgrading. For a database that ran the earlier
revision of migration 047, use the Compose migration service with the same
project name and override files as the running instance. The service recognizes
the archived checksum and applies the subsequent budget migration.

```bash
# Check migration status
docker compose run --rm migrate sqlx migrate info --source ./migrations

# Rebuild the migration image and run it
docker compose build migrate
docker compose run --rm migrate
```

### Frontend cannot reach the API

- Ensure `VITE_API_BASE_URL` in the frontend environment matches the API address.
- Check `CORS_ALLOWED_ORIGINS` in your `.env` — it must include the frontend's exact origin (scheme, host, and port).

### AI features are disabled

- Check that `AI_ENABLED=true` and `OPENAI_API_KEY` are set in the backend environment.
- Confirm the key is valid and the model name (`OPENAI_MODEL`) is available to the account.
- Restart the backend after changing AI settings.

### Webhook deliveries failing

- Verify the endpoint URL is reachable from the CloudAtlas host network.
- Check the webhook event log in **Settings → Webhooks** for error details.
- Ensure the endpoint returns HTTP 2xx within 30 seconds.
- Failed deliveries are retried up to 3 times by the background scheduler.

---

See the [Technical Design Document](design.md) for architecture and schema details, the [CI workflow](../.github/workflows/ci.yml) for automated checks, and the [API Reference](#13-api-reference) for examples.

## In-app Help Center and Data Flow

Open **Help Center** in Administration, or the question-mark button in the header for help on the current page. `/help` provides searchable English and Chinese guides for onboarding, CMDB, FinOps, data flow, allocation and troubleshooting. Articles have shareable URLs, for example `/help?article=allocation`, and links back into the relevant tools. The content ships with the application and does not depend on an external documentation service.

Open **Overview → Data Flow** (`/data-flow`) to inspect both ingestion paths:

```mermaid
flowchart LR
  A[Cloud discovery] --> B[Resources + CIs, atomic per resource]
  C[Provider billing] --> D[Resource/day source groups]
  D --> E[Daily expenses]
  B -->|organization + account + resource ID| E
  E --> F[Pool and cost-center allocation]
```

- **CI linkage coverage**: active resources with a matching non-deleted CI / active resources. No inventory displays a dash.
- **Unmatched expense rows**: daily expenses with no matching non-deleted CI. The complete identity prevents resources in different accounts from sharing costs.
- **Pool-unallocated cost**: expenses without a valid, non-deleted pool. This is independent of CI linkage.
- **Latest failed jobs**: failures among each account's most recent discovery and billing jobs. Timestamps and errors appear in the account table. A successful job can return zero records.
- **Period and currency**: billing metrics include today and the preceding 29 days. Monetary totals follow the account or organization reporting currency. The currency warning counts stored rows outside that currency. Workspace monetary fields require expense read access for the account, and the unallocated totals are shown separately by currency. The page refreshes every 15 seconds while visible.

### Import and retry behavior

Every input billing line contributes to its resource/day group; the provider details remain in `raw_expenses.cloud_specific.line_items`. Re-importing replaces the group's amount rather than appending duplicates, and aggregation retries even when no new source groups arrive. Processed counts represent daily resource groups, not provider line-item counts. Missing exchange rates fail the import before mislabeled costs are stored. For legacy AWS CUR in S3, the requested days select billing months. Configure the bucket and prefix. When the prefix contains more than one report, select a specific `report_name`. The importer pins the current monthly manifest, reads every listed CSV shard (plain, gzip or zip) and publishes all requested months together. An incomplete import preserves the last published version. A revised report replaces prior rows, including fees, credits, refunds and removed items.

On **Cost Explorer → Overview**, select an AWS account, open **AWS invoice reconciliation** and choose the billing month. The same report is available on **Billing Import** for accounts visible there. A financial reader sees the month’s latest attempt, last complete assembly, shard count and original-currency sums by payer and invoice. The signed total sums `lineItem/UnblendedCost`; usage charges show the subset for Usage, DiscountedUsage and SavingsPlanCoveredUsage. Compare the signed total with the provider invoice. Months imported before manifest tracking need a fresh complete import to supply these figures.

On **Cost Explorer → RI Coverage**, coverage and utilization have different denominators. For eligible shared Linux EC2 BoxUsage, coverage weights covered and eligible charges by their public On-Demand cost. Savings Plans utilization uses purchased and used commitments on recurring fee lines. EC2 RI utilization uses entitlement and unused hours over whole billing months. Check the account, dates, source version and original currency on each result. Missing fields, unsupported sources and incomplete periods show their reason.

Discovery writes the CI and resource projection in one transaction. A failed projection is reported as a failed job, not an update. Re-discovery preserves additional CI metadata and managed lifecycle states. Discovery and billing serialize their cost projections per account using PostgreSQL transaction locks. When observed jobs finish, the UI invalidates affected workspace data, including CMDB, resources, dashboards and allocation reports.

### Allocation rules and existing data

Pool and cost-center views reconcile **independently** to total spend; never add the two views together. Cost-center ownership follows the effective-dated service assignment, CI binding and account-scoped billing identity. Multiple paths to one center count once. Conflicting centers remain unallocated. Live reports use active service/CI bindings. Issued monthly snapshots preserve the result even when these bindings subsequently change.

These changes do not automatically modify historical bills or cloud resources. If previous imports discarded additional daily line items, re-import the relevant original billing period after checking the workspace currency and exchange rates. Changing currency alone does not convert historical data. Source data that was never stored cannot be reconstructed locally.
