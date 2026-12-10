# Makefile for bigquery-rs development

.PHONY: run watch docker-dev

# Runs the emulator natively on :4588, data in ~/.local/share/bq-local
run:
	BQ_LOG=info BQ_DATA=$(HOME)/.local/share/bq-local cargo run -j 2

# Runs with automatic re-compilation (requires cargo-watch)
watch:
	cargo watch -x run

# Builds and starts the docker compose service
docker-dev:
	docker compose -p bq-local up -d --build bigquery
