# Security policy

## Supported versions

Security fixes are made on the current default branch and included in the next
release. Older releases may not receive backports while the project is maintained
by a small team.

## Reporting a vulnerability

Do not disclose a suspected vulnerability in a public issue, discussion, log or
screenshot. Use GitHub's private vulnerability reporting feature from the
repository's **Security** tab. If private reporting is unavailable, open a public
issue containing no sensitive details and ask the maintainer for a private
contact channel.

Include the affected version, operating system and version, runtime/provider, reproduction
steps, expected impact and any suggested mitigation. Remove API keys, prompts,
model output, hostnames and other private workload data.

The most sensitive boundaries are provider authentication, intentionally remote
provider endpoints, parsing of local process/log data and the optional SSH
deployment helper. Native adapters send configured provider credentials to
loopback endpoints by default. Setting `provider.allow_remote_auth` to
`true` or `MLXTOP_ALLOW_REMOTE_AUTH=1` opts in to remote authentication.
Native provider adapters support verified HTTPS and do not follow redirects
or environment proxies. Plain HTTP, including the existing oMLX transport,
is unencrypted. Use HTTPS or a trusted tunnel for remote access.

Both `mlxtop serve` and `mlxtop proxy` are opt-in loopback listeners.
They reject requests whose Host header names a non-loopback host.

`mlxtop serve` exposes metrics and snapshots. It accepts only GET
and HEAD, with request headers of at most 8 KiB within two seconds, and
sends no CORS headers. It accepts no input beyond the request
line and headers and changes nothing. Any local user or process can read its
answers, which name the runtime and model; reach it from another machine
through an SSH tunnel.

`mlxtop proxy` forwards client requests, including client-supplied
authorization headers, to the configured upstream over plain HTTP. The
native adapter credential setting does not filter these headers. Any local
client that can reach the listener can make requests through it. Use a
trusted upstream and a tunnel for traffic crossing a network.

`mlxtop compare` sends synthetic prompts to the local ports you specify.
Confirm that each server serves the model locally if requests must stay on
the machine.

mlxtop writes local diagnostic logs to `~/Library/Logs/mlxtop/mlxtop.log` on
macOS, `~/.local/state/mlxtop/mlxtop.log` on Linux and
`%LOCALAPPDATA%\mlxtop\mlxtop.log` on Windows. These logs may contain system counters and model/provider names, but
the logger intentionally excludes prompts, model output, request bodies and
provider API keys. Remove or redact the relevant log before sharing it.
A `--record` file holds the machine's readings and the runtime's request ids,
model names and token counts, never prompts, output or process command lines,
and is created readable by its owner only (recordings made by 3.3.0 do contain
runtime command lines).
The usual speeds mlxtop keeps across sessions are in
`~/Library/Application Support/mlxtop/baselines.json` on macOS,
`~/.local/state/mlxtop/baselines.json` (or under `$XDG_STATE_HOME`) on Linux
and `%LOCALAPPDATA%\mlxtop\baselines.json` on Windows: speeds, the machine's
model identifier, chip and RAM, and runtime, model and version names, never
prompts, output, request ids, command lines or process names. The file is
readable by its owner only, in a folder only its owner can open, is never
sent anywhere, and is turned off by `"baselines": false` (Settings).

Two optional features write metadata beside `baselines.json` even if
speed baselines are disabled. [Proxy state](docs/USER_GUIDE.md#live-readings-through-mlxtop-proxy)
includes addresses, model names, request IDs, timings and counts in
`proxy-ENGINE.json`. [Comparison results](docs/USER_GUIDE.md#verify-and-learn-from-a-comparison)
from `compare` and `proxy --learn-plan` go to `advisor-trials-v1.json`.
Neither file includes prompt or response bodies. Review metadata before
sharing any file.

`mlxtop update` and the install scripts check each download against the
release's `SHA256SUMS`. That detects a damaged download; because the checksum
file comes from the same release, authenticity rests on TLS and on the GitHub
repository itself.

Reports will be acknowledged and assessed on a best-effort basis. Please allow
time to investigate before public disclosure.
