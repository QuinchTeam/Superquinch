# Superquinch governance

Superquinch is a community source project in the [QuinchTeam organization](https://github.com/QuinchTeam/Superquinch). The project code is available under the [MIT license](LICENSE). Third-party components, specifications and their notices keep their original terms. See [release notices](docs/implementation/notices.md).

## Responsibilities

- Contributors can open issues and propose focused changes. Follow [the contribution guide](CONTRIBUTING.md) and include reproducible evidence. Avoid user data, credentials, account details and proprietary logs.
- Repository maintainers with the appropriate GitHub role review changes, resolve disputes and decide the supported configuration matrix. Record decisions affecting trust, compatibility or migration in a public architecture decision record. Keep vulnerability details in [private reporting](SECURITY.md).
- Repository administrators control membership, workflow settings, protected environments and the list of eligible reviewers. Minimize access and remove it when a role ends. This document grants no GitHub permission.
- A release needs a designated operator and a different authorized reviewer. The reviewer inspects the exact candidate checksums and qualification evidence before approval. If no independent reviewer is available, keep working from source.

Explain user impact, risks and tradeoffs in the issue or pull request. Prefer tests or small experiments for disputed behavior. When maintainers disagree on a safety or compatibility change, leave the existing behavior in place or disable an unsafe path. Record the open question and evidence needed for a decision. There is no automatic approval after a waiting period.

## Support and compatibility

The project is pre-release. Maintenance targets current `main`. No service-level commitment, supported binary release or long-term support branch exists. Use [GitHub Issues](https://github.com/QuinchTeam/Superquinch/issues) for non-sensitive bugs and improvements. Report actual behavior, revision, OS, reproducible steps, expected outcome and relevant tests. A failing fake reproduction is usually enough.

Keep experimental harnesses and editors labeled by version and authentication evidence. A third party can change a protocol or withdraw an entitlement independently. Maintainers may suspend a provider when isolation, approval or cleanup is uncertain. Never share a login to reproduce an issue.

Until a stable policy is approved, schema, private RPC and pre-1.0 compatibility may change. Record changes in the [changelog](CHANGELOG.md) and exercise [backup and rollback](docs/implementation/recovery.md). A stable proposal must name supported OS and client versions, migration and deprecation commitments, support owners, security response process and withdrawal plan. Follow the [release checklist](docs/implementation/release.md) for each candidate. A merge, push or successful test run confers no authority to publish.
