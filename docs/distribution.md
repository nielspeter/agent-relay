# Distribution

[Native builds](https://github.com/nielspeter/agent-relay/actions/workflows/native.yml) runs on pushes, pull requests and manual dispatch. The matrix tests the native archive on Apple Silicon, Linux ARM64 and Linux x86-64. The package preview combines those tested binaries, checks the formula syntax, installs npm into a temporary prefix and exercises the launcher on Apple Silicon. CI has read-only repository access. These workflows do not create tags or publish releases.

| Interface | Name |
| --- | --- |
| Repository | `nielspeter/agent-relay` |
| Planned npm package | `@nielspeter/agent-relay` |
| Planned Homebrew tap and formula | `nielspeter/tap/agent-relay` |
| Local executable and MCP server | `relay` |
| Skill in Codex and Claude Code | `$relay` and `/relay` |

Before installing check `command -v relay`. Package managers may share a bin directory with another program named `relay`. The current service templates and MCP setup examples use `~/.local/bin/relay`. Substitute the actual absolute executable path when using a different prefix.

## Apple Silicon signing

[Sign Apple Silicon](https://github.com/nielspeter/agent-relay/actions/workflows/sign.yml) runs only by manual dispatch on `main` in the upstream repository. It rebuilds all targets from the same commit, then signs the tested ARM64 executable on a separate GitHub-hosted Mac. Keep the `macos-signing` environment restricted to the main branch and require owner review. Inspect the commit and workflow before approving each deployment. Never put signing material in a checkout, issue, artifact or chat.

Using this hosted workflow requires choosing to entrust a copy of the signing identity to GitHub. To keep the key exclusively on a personal Mac, leave the environment empty and use the native build artifacts for local signing instead.

For hosted signing, the owner configures the following **environment secrets** in GitHub Settings → Environments → macos-signing. Follow [GitHub’s certificate instructions](https://docs.github.com/en/actions/how-tos/deploy/deploy-to-third-party-platforms/sign-xcode-applications) for exporting and encoding the identity.

| Secret | Purpose |
| --- | --- |
| `MACOS_P12_BASE64` | Base64-encoded password-protected PKCS#12 containing one Developer ID Application identity and private key |
| `MACOS_P12_PASSWORD` | Password for that export |
| `APPLE_ID` | Apple account for notarization |
| `APPLE_TEAM_ID` | Developer team for notarization |
| `APPLE_APP_PASSWORD` | App-specific password for notarization |

The last three secrets apply only if the **notarize** input is enabled. Signing uses a temporary keychain, hardened runtime and timestamp. The keychain is removed before the optional submission to Apple. Notarization requires an Accepted response. The workflow rechecks the signature after repackaging and regenerates the checksum. The artifact contains a standalone CLI, without a stapled installer ticket. Test a downloaded build on a clean Mac before distributing it.

## Stage a release

Use the two Linux archives and the final signed Mac archive from **one** successful signing run. The signed and ordinary Mac tarballs have the same filename. Keep their artifacts separate. Use the signed or notarized package-manager artifact from that run. It incorporates the final Mac binary and checksum.

To generate the package-manager files locally, place exactly those three archives and matching `.sha256` files in a directory. From a checkout at the same commit, use Python 3.11+ and npm.

```sh
python3 scripts/packages.py /path/to/archives
```

This writes a scoped npm tarball and `agent-relay.rb` to `dist/packages/`. The npm launcher selects a bundled binary and runs it directly without an install script or a network download. The formula expects the exact archives at a matching `vVERSION` GitHub release. Check release availability and install the formula from a test tap before updating `nielspeter/homebrew-tap`. Publishing to npm, GitHub Releases and the tap are separate maintainer actions.
