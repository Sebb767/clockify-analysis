# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.
It's purpose is to generate timecard reports, analyse remaining contract hours and enter data automatically.

## General

Be short and concise.
Ask clarifying questions if necessary, do not assume things.
Do not, under no circumstances, install any other dependencies without asking.
Avoid new dependencies, if possible, and if it is the best way, ask and point out why it is necessary.

## Project

Rust CLI tool for analyzing Clockify time-tracking data. Currently in early development (Rust edition 2024, no dependencies yet).

## Commands

```bash
cargo build          # compile
cargo run            # build and run
cargo test           # run all tests
cargo test <name>    # run a single test by name
cargo clippy         # lint
cargo fmt            # format code
```
