# Security Policy

Please **do not** open a public GitHub issue for a vulnerability.

## Reporting

Use GitHub [private vulnerability reporting](https://github.com/DR4G4NS/Oxide/security/advisories/new).

Include:

- Oxide version or git commit
- What happens vs what you expected
- A minimal repro (flags, map if you can share one, client build)

We will acknowledge the report and work on a fix before any public write-up.

## Scope

**In scope:** remote crashes, unauthorized admin, wire or world-state corruption a vanilla 160.9 or 160.5 client can trigger, secrets in logs.

**Out of scope:** missing vanilla features already listed in the README, client-side bugs, filling the server with legitimate players up to `--max-players`.

## Administration

Keep `config socketInput` disabled on shared machines. The optional TCP operator console accepts one unauthenticated connection at a time on loopback and can issue any console command. Do not forward its port. Limit write access to the working directory, including saved `startCommands`. Review them before restoring an administration file from another operator.

Treat `admin-data.json`, `logs/` and save directories as private. Player history may include addresses, names and UUIDs. Omit them from public reports. Oxide stores a fingerprint of the server-specific client identifier for role and whitelist checks.

The launcher refuses to listen if it cannot read or parse an existing `admin-data.json`. Keep a backup and repair or restore the file before restarting. A missing file is treated as a new installation.

Review UUID-only permissions when migrating a server. An entry granted before the first connection, including a legacy grant, is bound to the first admitted client's identifier. Verify the owner's identity before granting access and keep the server private during migration. Client-provided identifiers offer limited authentication. Use network access controls when identities matter.

## Supported versions

Only the latest `0.2.x` on `main` receives security fixes.
