# Security policy

Granule is experimental. Security fixes land on `main` and are released for the latest published minor version, currently **0.1.x**. Older minor versions have no separate maintenance branches. Use the latest patch release from [crates.io](https://crates.io/crates/granule-mp3) or [GitHub](https://github.com/djschilling/granule-mp3/releases/latest).

## Reporting a vulnerability

Use [GitHub private vulnerability reporting](https://github.com/djschilling/granule-mp3/security/advisories/new) or email [David Schilling](mailto:davejs92@gmail.com) privately with **Granule security** in the subject. Please keep security reports out of public issues, discussions and pull requests until a fix is available.

Include the affected revision, operating system, CPU architecture, Rust version and the smallest steps needed to reproduce the problem. Describe the impact and whether the problem affects the CLI, the library or the optional reference tools. Use a short synthetic sample or a generator if audio is needed. Remove credentials, private recordings and identifying paths.

For ordinary encoding bugs and sound quality reports, use the bug report template.
