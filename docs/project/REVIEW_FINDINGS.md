# Review Findings Register

Every finding is recorded with its severity, its disposition and the change that resolves it. "Accepted" means root checked the reasoning, not just that a reviewer said so. "Declined" must give a reason.

## Review ZRC: CONTRACTS.md v1.0 (`1a66306`)

**Reviewer:** codex_ws5 / gpt-6.2-sol, task `5cb46792`, 2026-12-10. **Verdict:** freeze with amendments.

| ID | Sev | Finding (short) | Disposition | Resolution |
|---|---|---|---|---|
| ZRC-01 | High | MSIX `uap:Protocol` has no `Parameters`; use `uap3` | Accepted | v1.1 §5 |
| ZRC-02 | High | Callers of `/api/link` and links are unauthenticated | Partly accepted: exact Host + Origin, JSON, no CORS. Declined: caller rendezvous (D-010; PKCE + state cover it) | v1.1 §7, D-010 |
| ZRC-03 | High | Listening port ≠ ready owner; cold-start races | Accepted | v1.1 §6–7, D-011 |
| ZRC-04 | High | Callback acceptance and token save need one attempt lifecycle | Accepted | v1.1 §8 |
| ZRC-05 | Medium | Loopback accepts a denial before checking state | Accepted | v1.1 §8 |
| ZRC-06 | Medium | Custom scheme collisions | Accepted: reverse-domain scheme | D-009, v1.1 §1–2 |
| ZRC-07 | Medium | Parsing and registry rules ambiguous | Accepted | v1.1 §2, §5 |
| ZRC-08 | Medium | Callback data in logs, errors, Hosting logs | Accepted; root checks Firebase Hosting request logging before deploy | v1.1 §3, §8 |
| ZRC-09 | Medium | Site layout's language redirect; auto-open fallback; headers | Accepted | v1.1 §3 |
| ZRC-10 | Medium | CLI registration, alternate ports, focus, messages | Accepted | v1.1 §6–7 |
| ZRC-11 | Medium | Config precedence; dev secret; effective ID check | Accepted | v1.1 §1, §8, D-012; root preflight `config show` on the ZIP |
