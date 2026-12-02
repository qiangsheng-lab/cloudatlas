# CloudAtlas Documentation

This directory contains the documentation for CloudAtlas — a unified FinOps + CMDB platform.

## Start here

| Document | Audience | What's inside |
|----------|----------|---------------|
| [Quickstart](quickstart.md) | Everyone | From clone to running platform in ~10 min — Docker or hot-reload dev setup, login, verification, tour |
| [User Guide](user-guide.md) | Everyone | Workspace and organization scopes, cost and asset workflows, governance, administration, and troubleshooting |
| [System Keyboard Shortcuts](user-guide.md#system-keyboard-shortcuts) | Everyone | macOS and Windows/Linux shortcuts for search, Copilot, overlay dismissal, focus navigation, and panel resizing |
| [README](../README.md) | Everyone | Project overview, feature list, quick start, architecture summary |
| [Product & Architecture Review](product-architecture-review.md) | Contributors / Product | Current module map, verified defects and fixes, architecture boundaries, and follow-up priorities |
| [Architecture Design](design.md) | Contributors | Full technical design: data model, modules, scheduler, API layout |
| [FinOps + CMDB Intro](intro-finops-cmdb.md) | Everyone | Domain background: what FinOps and CMDB mean, and how CloudAtlas models them |

## Operations

| Document | What's inside |
|----------|---------------|
| [Alibaba Cloud Account Permissions (中文)](aliyun-account-permissions.md) | Configure RAM, billing, and ACK access and validate each collection path |
| [Object Storage](object-storage.md) | Inventory formats, ownership, allocation, and duplicate evidence |
| [Host Listener Inventory (中文)](cmdb-process-inventory.md) | Enroll hosts and submit signed Linux process and listener evidence |
| [Quickstart Deployment](quickstart.md) | Start and verify the Docker or development stack |

## Engineering

| Document | What's inside |
|----------|---------------|
| [Frontend Design System](../CONTRIBUTING.md#frontend-design-system) | Semantic light/dark tokens, shared components, responsive tables, keyboard access, and frontend validation |
| [Development and Testing](../CONTRIBUTING.md#testing) | Prerequisites, tests, and workflow expectations are documented in the contributor guide |
| [AI Copilot Design](ai-copilot-design.md) | Conversational cost assistant: docking panel, page context, provider config |
| [Open-Source Spec](opensource-github-spec.md) | GitHub launch plan — slogan, description, topics, social preview, settings, release strategy |

> Interactive API documentation (Swagger UI) is served by the running backend at `http://localhost:8080/swagger-ui/`.
