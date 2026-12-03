# Relatable: Collect, Correct, Connect!

Relatable (rltbl) is a tool for collecting, correcting, and connecting your data.

It preserves invalid data while you're in the process of cleaning it, and it helps you connect your data to controlled terminologies and data standards. You can use Relatable as a web app, as a command-line tool, in a notebook like Jupyter, or from your favourite programming language.

This early version of Relatable has many missing features and bugs, but hopefully shows where we're headed!

## Install

Download a binary for your platform from the [latest release](https://github.com/rltbl/relatable/releases/latest).

Or use [Cargo](https://dev-doc.rust-lang.org/stable/cargo/index.html), the Rust package manager, to build Relatable with `cargo build`.

## Usage

Run `rltbl help` to get a full list of commands and options.

Here's a quick way to get started:

```shell
# Initialize a demonstration database:
rltbl demo --name vaccine --force
# Run a local web server:
rltbl serve
```

## Further reading:

- [Editing your data](doc/history.md)
- [Adding and removing messages](doc/message.md)
- [Tracking **rltbl** changes using Git](doc/git.md)

## Contributing

Contributions, issues, and feature requests are welcome!
Please read our [contribution guidelines](CONTRIBUTING.md)
and [code of conduct](CODE_OF_CONDUCT.md).

# License

Copyright © 2026 [Knocean, Inc.](https://knocean.com)
This project is [MIT](LICENSE) licensed.
