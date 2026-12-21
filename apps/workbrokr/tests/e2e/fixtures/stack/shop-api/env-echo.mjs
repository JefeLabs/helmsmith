#!/usr/bin/env node
// The e2e stack's refresh entry: writes what the stack's commands are given to
// $PROOF_DIR/<COMPOSE_PROJECT_NAME>.json, outside every folder workbrokr writes, and prints nothing.
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';

const { COMPOSE_PROJECT_NAME, SLOT, REPO_API, REPO_WEB, PAYMENTS_TEST_KEY, PROOF_DIR } =
  process.env;
writeFileSync(
  join(PROOF_DIR, `${COMPOSE_PROJECT_NAME}.json`),
  JSON.stringify({ COMPOSE_PROJECT_NAME, SLOT, REPO_API, REPO_WEB, PAYMENTS_TEST_KEY }),
);
