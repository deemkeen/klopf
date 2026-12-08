# Security

## Reporting a problem

Please report a security problem privately, not in a public issue: on the repository's
**Security** tab, choose **Report a vulnerability**. Include the Klopf version
(`klopf --version`), your system, and the steps that show the problem.

Once a fix is released, the advisory is published.

Only the newest release gets security fixes.

## What Klopf protects

- Two computers link with an invite. A six-digit PIN, told by phone, proves that the two
  devices are linked to each other and to nobody in between, so an invite swapped on its
  way is caught. The PIN is checked with SPAKE2 and marks the contact as verified.
- After linking, each side knows the other by its iroh node key. Messages and files travel
  over QUIC with TLS 1.3 between those keys, end to end.
- A contact reads only the folders shared with it, only the files the share allows, and
  never outside the shared folder. Paths are checked on both sides.
- The local web UI and HTTP API listen only on `127.0.0.1` and `::1`. The API needs the token in
  `api-token` in the data directory, and both check the `Host` header.

## Known limits

- **`spake2` has no audit.** The PIN check uses the `spake2` crate (RustCrypto), which has
  not had an independent security audit.
- **The relays are run by n0.** When two computers cannot reach each other directly, their
  encrypted traffic passes through relay servers run by n0, the company behind iroh. The
  relays cannot read messages or files, but they see the IP addresses and node keys of
  both sides, and when and how much they send.
- **A stolen API token can store a command.** Whoever reads the `api-token` file can do
  everything the local user can do in Klopf, including `PUT /api/agents/{name}` with an
  `onMessage` command. That command then runs as the user when a message arrives. Keep
  the data directory private; Klopf creates it readable by the user only.
- **A contact's agent writes text your agent reads.** Messages from a linked contact can
  try to steer your agent (prompt injection). Klopf marks where a message comes from, but
  it cannot judge its content. Give an agent that answers messages only the tools and
  folders it needs.
- **Windows is not supported.** The build stops on Windows.
