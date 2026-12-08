# Makefile - convenience targets for rng-tools-rs
#
# 20261208 - Created by Claude (claude.ai, Anthropic) - scottfk

REFERENCE ?= ../rng-tools

.PHONY: all reference check vmcheck clippy fmt clean

all:
	cargo build --release

reference:
	tools/build-reference.sh $(REFERENCE)

check:
	@test -x $(REFERENCE)/rngd || tools/build-reference.sh $(REFERENCE)
	RNG_TOOLS_REFERENCE=$(abspath $(REFERENCE)) cargo test --release

vmcheck:
	@test -x $(REFERENCE)/rngd || tools/build-reference.sh $(REFERENCE)
	RNG_TOOLS_REFERENCE=$(abspath $(REFERENCE)) cargo test --release -- --ignored --test-threads=1

clippy:
	cargo clippy --all-targets -- -D warnings

fmt:
	cargo fmt

clean:
	cargo clean
