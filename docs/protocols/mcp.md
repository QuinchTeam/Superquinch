# Local MCP tool gate

Superquinch implements a restricted [MCP client](../../crates/mcp/src/lib.rs) for one manually authorized tool invocation over local stdio. An editor can identify a configured server. Only the daemon can authorize the workspace, select the approved command and submit an invocation. A model suggestion, an ACP server entry, server metadata and repository instructions grant no permissions.

## Private policy

Keep `mcp.json` in the daemon's private data directory, outside every checkout. Use one entry per tool label. This example expects a reviewed server exposing `find.note`. Replace the illustrative executable digest and path with the actual installation before use.

```json
{
  "tools": [
    {
      "name": "notes",
      "principal": "personal",
      "workspace": "example",
      "server": "local-notes",
      "binary": "/opt/local-tools/notes-server",
      "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "args": ["--stdio"],
      "tool": "find.note",
      "schema_sha256": "e3dce8d1afb8d03604af3bc6729219a5cd7df05558807b6e44e391d56fdf75d9",
      "timeout_ms": 10000
    }
  ]
}
```

| Field | Meaning |
| --- | --- |
| `name` | Local tool label. Select this when requesting the operation. |
| `principal`, `workspace` | Exact owner profile and registered repository labels resolved by the host. These and `name` use 1–64 ASCII letters, digits, underscores or hyphens. |
| `server`, `tool` | Approved editor server label and case-sensitive MCP tool name. Up to 128 ASCII letters, digits, dots, hyphens or underscores each. The server label is independent of self-reported `serverInfo`. |
| `binary`, `sha256` | Absolute executable path up to 2,048 UTF-8 bytes and its reviewed [supervisor pin](../architecture/supervision.md#trust-and-discovery). |
| `args` | Optional fixed arguments, default `[]`. Maximum 64 arguments, 2,048 bytes each and 16 KiB total. Pass no secrets. |
| `schema_sha256` | SHA-256 of the complete reviewed `inputSchema` for this tool. Use 64 lowercase hexadecimal characters for both pins. |
| `timeout_ms` | Whole process deadline, 1–60,000 ms. Filesystem preflight and cleanup have additional costs. |

For a trusted native installation, compute the executable pin with `sha256sum /opt/local-tools/notes-server` on Linux, `shasum -a 256 /opt/local-tools/notes-server` on macOS or `(Get-FileHash -Algorithm SHA256 -LiteralPath $path).Hash.ToLowerInvariant()` on Windows. Unix script pins also cover the interpreter. Use `Program::check_excluding` and hex-encode `Program::sha256()` for that case. Review the source of the installation, fixed arguments and any files loaded transitively.

Review the server's exact input schema before pinning. This schema matches the example, with `{"text":"checkpoint"}` as one possible argument object.

```json
{
  "type": "object",
  "properties": { "text": { "type": "string" } },
  "required": ["text"]
}
```

Use [schema_digest](../../crates/mcp/src/schema.rs), or reproduce its calculation for this example with Python 3. It sorts object keys recursively, preserves array order, writes compact UTF-8 JSON with no trailing newline and hashes those bytes.

```python
import hashlib
import json

schema = {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]}
data = json.dumps(schema, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
print(hashlib.sha256(data.encode("utf-8")).hexdigest())
```

A changed schema requires fresh review, even when only a description changes. The client never learns a new pin by trusting the server at call time. The daemon rejects ambiguous labels and conflicting launch settings for the same scoped server. Keep this file owner-only. Configure the same server label, absolute command, ordered arguments and empty environment in the client. After connecting, submit `/mcp notes {"text":"checkpoint"}` and review the exact arguments in the one-time permission request. This operation requires a trusted primary Git checkout on Unix. The editor path supports up to eight servers and sixteen selected tool labels. Text requests and arguments are retained in the local session transcript.

## Authorization and delivery

1. Resolve the authenticated principal and approved canonical primary or linked checkout. Verify Git identity and scope in the host. The gate also rejects aliases, a missing `.git` marker, symlink markers and unsupported marker types. A valid marker shape alone cannot authenticate a Git repository.
2. For an editor's stdio proposal require an exact match on server label, principal, repository, absolute command string and ordered arguments. Require an empty environment. Reject other transports. A match only identifies a private entry.
3. Present the exact operation for operator consent. `Tool::authorize` binds the SHA-256 digest of the typed private entry and the sorted argument object. The daemon binds the operation ID, checkout identity and current authority, then persists a reservation before dispatch. Recheck ownership and approval just before invoking. Never accept a caller-provided digest as authority.
4. [invoke](../../crates/mcp/src/lib.rs) compares the approved request fingerprint, rechecks the executable outside the project and protected roots and starts a single supervised process. The process receives fixed arguments and a fresh temporary home. No API key, shell environment or agent conversation is forwarded. Tool arguments travel over stdin.
5. A process sends at most one `tools/call`. A lost reply, incomplete result, bad exit or uncertain cleanup after dispatch yields an uncertain outcome. Never reconnect and resend automatically. On reconnect or crash recovery the host must look up the durable operation ID and return the recorded outcome or require reconciliation. A tool's idempotence hint cannot authorize a second call.

## Protocol decisions

Reviewed the official [revision index](https://modelcontextprotocol.io/docs/2026-07-28/learn/versioning) and the following specifications on **2026-12-30**. This gate supports a narrow subset of the current and last handshake-based revisions. It does not claim interoperability with every MCP server.

- Follow the [stdio binding](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio). Exchange one UTF-8 JSON-RPC 2.0 message per line. Ignore bounded stderr. Close stdin on completion and require clean EOF and exit. The supervisor bounds process lifetime and terminates the process group or job on failure.
- Probe first with [server/discover](https://modelcontextprotocol.io/specification/2026-07-28/schema#discoverresult). For `2026-07-28`, include the [protocol version, client identity and empty capabilities](https://modelcontextprotocol.io/specification/2026-07-28/basic#_meta) in every request's `params._meta`. Require a mutually supported revision and an advertised tools capability. Recognized modern errors, including unsupported version, stop the exchange. There is only one supported modern version.
- Follow [backward compatibility](https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning) for other well-formed JSON-RPC probe errors or a silent peer. The probe response budget is one-third of the process deadline, clamped to 1–2,000 ms. Send [initialize and notifications/initialized](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle) for `2025-11-25` and check the selected version, server identity shape and tools capability. Malformed replies and broken transports stop negotiation.
- Use [tools/list and tools/call](https://modelcontextprotocol.io/specification/2026-07-28/server/tools) or their [legacy equivalents](https://modelcontextprotocol.io/specification/2025-11-25/server/tools). Finish pagination before dispatch. Reject duplicate names, absent targets and any mismatch with the pinned schema. Ignore instructions, annotations, icons and claimed server identity when deciding access.
- Accept a completed result with text blocks only. A missing `resultType` is treated as complete for backward compatibility. Record the server's `isError` flag in the timeline. A reported error fails the task, suppresses its untrusted diagnostic and leaves the session available. Extra input requests, sampling, root requests, remote transports, structured output and background tasks are outside this gate. No automatic retry, credential prompt, explicit MCP cancellation API or server-initiated operation is implemented.

## Limits and remaining risks

| Surface | Bound |
| --- | --- |
| Protocol | At most 64 KiB per parsed frame, 256 KiB total during negotiation and invocation, 32 JSON levels and 16 ignored logging or progress notifications. Reject duplicate keys, mismatched IDs and conflicting result/error fields. [Supervisor transport bounds](../architecture/supervision.md#transport-and-cleanup) apply before parsing. |
| Listing | Eight pages, 256 unique tool names, distinct cursors up to 1,024 bytes. Each invocation probes and revalidates independently. |
| Input | Compact argument object up to 4,096 UTF-8 bytes. Maximum nesting depth eight, 32 properties or array elements per container. No nulls, floats or integers outside the safe range from −(2⁵³−1) to 2⁵³−1. |
| Output | 1–16 text blocks, at most 4,096 bytes joined with LF. Reject malformed, empty or oversized content. Replace suspicious credential strings, terminal controls and directional formatting with a redaction marker. |

The approved [schema subset](../../crates/mcp/src/schema.rs) defaults to [JSON Schema 2020-12](https://modelcontextprotocol.io/specification/2026-07-28/basic#json-schema-usage). An explicit dialect must use `https://json-schema.org/draft/2020-12/schema`. Schemas are limited to 16 KiB in compact form. Every node needs a single `type`. The root is an object. Use `properties` and `required` for objects, `items` for arrays, and `string`, `boolean` or `integer` for scalar fields. Scalar enums may hold up to 32 distinct typed values. Titles and descriptions are allowed. The gate always rejects undeclared fields, even when `additionalProperties: false` was omitted. Field names use the tool-name syntax with credential labels excluded. References, composition, other assertions, output schemas and unsupported dialects are rejected. No remote reference is fetched.

**Trust the installed server and its dependencies before enabling a tool.** A server runs with the operator's OS privileges and can act during startup, before a schema is checked. It may read files, contact external services or write to the repository. The supervisor provides lifecycle control without filesystem or network confinement. Hashes do not cover unpinned libraries or downstream commands. Screening may miss encoded or unfamiliar secrets. Treat every result as untrusted data and keep credentials out of requests and responses.

## Verification

Run `cargo test --locked -p superquinch-mcp`. [Protocol transcripts](../../crates/mcp/src/client/tests.rs) cover both revisions, silence, schema drift, pagination, error handling and ambiguous outcomes. [Policy tests](../../crates/mcp/tests/policy.rs) check exact editor matching, authentication scope and argument restrictions. [Unix subprocess fixtures](../../crates/mcp/tests/stdio.rs) exercise a disposable server, marker validation, timeout, EOF and disconnect without a second call. The [daemon integration tests](../../apps/cli/tests/daemon/ide.rs) prove that replay after restart does not re-invoke the server.
