/**
 * Writes `schema/conformance.json`: the four conformance fixture sets of
 * `src/fixtures.ts` as plain JSON, so an implementation in another
 * language replays them without running TypeScript. Run through
 * `pnpm conformance`, which also formats the file;
 * `src/conformance-artifact.test.ts` fails when it drifts.
 */
import { writeFileSync } from 'node:fs';
import {
  EXPRESSION_CASES,
  SCHEMA_CASES,
  UNSUPPORTED_CASES,
  VALIDATION_CASES,
} from '../src/fixtures.ts';

const out = new URL('../schema/conformance.json', import.meta.url);
const artifact = {
  expressionCases: EXPRESSION_CASES,
  validationCases: VALIDATION_CASES,
  schemaCases: SCHEMA_CASES,
  unsupportedCases: UNSUPPORTED_CASES,
};
writeFileSync(out, `${JSON.stringify(artifact, null, 2)}\n`);
