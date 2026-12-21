/**
 * Drift guard for the generated conformance artifact: the four fixture
 * sets of `fixtures.ts`, written as plain JSON in
 * `schema/conformance.json` so an implementation in another language
 * replays them without running TypeScript. A fixture change that skips
 * `pnpm conformance` fails here.
 */
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { EXPRESSION_CASES, SCHEMA_CASES, UNSUPPORTED_CASES, VALIDATION_CASES } from './fixtures.ts';

function checkedIn(): Record<string, unknown> {
  return JSON.parse(readFileSync(join(__dirname, '..', 'schema', 'conformance.json'), 'utf8'));
}

describe('generated conformance artifact', () => {
  it('schema/conformance.json matches the fixtures (run `pnpm conformance` after fixture changes)', () => {
    const built = JSON.parse(
      JSON.stringify({
        expressionCases: EXPRESSION_CASES,
        validationCases: VALIDATION_CASES,
        schemaCases: SCHEMA_CASES,
        unsupportedCases: UNSUPPORTED_CASES,
      }),
    );
    expect(checkedIn()).toEqual(built);
  });

  it('holds exactly the four fixture sets', () => {
    expect(Object.keys(checkedIn()).sort()).toEqual([
      'expressionCases',
      'schemaCases',
      'unsupportedCases',
      'validationCases',
    ]);
  });
});
