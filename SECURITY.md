# Security Policy

## Supported versions

Security fixes target the latest `0.1.x` release line (currently `0.1.3`).

## Reporting a vulnerability

Please report vulnerabilities privately through the repository's GitHub
security advisories page (`Security` → `Report a vulnerability`) rather than a
public issue. Include the affected version, a minimal reproduction and the
impact. You can expect an acknowledgement and a status update in the advisory
thread; please allow time for a fix before public disclosure.

Useful areas to report include path traversal through filenames or custom
templates, TLS verification being bypassed unexpectedly, unsafe checkpoint
parsing, credential leakage in logs/errors, and panic or resource-exhaustion
bugs reachable from server-controlled responses.

This is a small volunteer project, so no formal response-time SLA is promised.
