import { describe, expect, it } from 'vitest';
import { toErrorBody, WorkkitError } from '../core/index.js';
import { MASK, MIN_MASKED_LENGTH, secretMasker } from './mask.js';

// made up: no real secret is ever read by these tests
const SECRET = 'sk_test_0000mask0000';

describe('secretMasker', () => {
  it('masks a value of 8 bytes or more everywhere, and leaves shorter ones', () => {
    const mk = secretMasker(['A', 'B'], { A: SECRET, B: 'short' });
    expect(mk.text(`x ${SECRET} y`)).toBe('x [secret] y');
    expect(mk.text('short')).toBe('short');
    expect(mk.deep({ a: [SECRET], b: { c: `${SECRET}!` } })).toEqual({
      a: ['[secret]'],
      b: { c: '[secret]!' },
    });
    const e = mk.error(
      new WorkkitError('HEALTH_TIMEOUT', `last probe: ${SECRET}`, { last: SECRET }),
    ) as WorkkitError;
    expect([e.code, e.message, e.details]).toEqual([
      'HEALTH_TIMEOUT',
      'last probe: [secret]',
      { last: '[secret]' },
    ]);
  });

  it('the limit is 8 bytes, counted as UTF-8', () => {
    expect([MASK, MIN_MASKED_LENGTH]).toEqual(['[secret]', 8]);
    const mk = secretMasker(['A', 'B', 'C'], { A: '1234567', B: '12345678', C: 'ééé' });
    expect(mk.text('1234567 12345678')).toBe('1234567 [secret]');
    // three characters, six bytes: not masked
    expect(mk.text('ééé')).toBe('ééé');
    expect(secretMasker(['C'], { C: 'éééé' }).text('éééé')).toBe('[secret]');
  });

  it('masks the longest value first, and each long line of a multi-line value', () => {
    const mk = secretMasker(['SHORT', 'LONG', 'PEM'], {
      SHORT: 'abcdefgh',
      LONG: 'abcdefgh-ijklmnop',
      PEM: 'line-one-of-it\nline-two-of-it\nend',
    });
    expect(mk.text('abcdefgh-ijklmnop abcdefgh')).toBe('[secret] [secret]');
    expect(mk.text('saw line-two-of-it only')).toBe('saw [secret] only');
    expect(mk.text('end')).toBe('end');
  });

  it('names absent, empty or undeclared are not masked; with nothing to mask, everything passes as it is', () => {
    const mk = secretMasker(['A', 'B'], { A: '', OTHER: SECRET });
    expect(mk.text(SECRET) === SECRET).toBe(true);
    const err = new WorkkitError('HEALTH_TIMEOUT', 'x');
    expect(mk.error(err)).toBe(err);
    const value = { a: ['b'] };
    expect(mk.deep(value)).toBe(value);
  });

  it('deep leaves what is not a string, an array or a plain object as it is', () => {
    const mk = secretMasker(['A'], { A: SECRET });
    const when = new Date(0);
    expect(mk.deep({ n: 1, t: true, z: null, u: undefined, when, s: SECRET })).toEqual({
      n: 1,
      t: true,
      z: null,
      u: undefined,
      when,
      s: '[secret]',
    });
  });

  it('any other error leaves as an Error with its message masked', () => {
    const mk = secretMasker(['A'], { A: SECRET });
    const plain = mk.error(new Error(`broke on ${SECRET}`));
    expect(plain).toBeInstanceOf(Error);
    expect((plain as Error).message).toBe('broke on [secret]');
    const thrown = mk.error(`a string with ${SECRET}`);
    expect(JSON.stringify(toErrorBody(thrown)).includes(SECRET)).toBe(false);
  });

  it('a value printed without its leading or trailing whitespace, or a CR, is still masked', () => {
    const mk = secretMasker(['A', 'B', 'C'], {
      A: 'abcdefgh-ij  ',
      B: '\tklmnopqr-st',
      C: 'uvwxyzab-cd\r',
    });
    expect(mk.text('x abcdefgh-ij')).toBe('x [secret]');
    expect(mk.text('x klmnopqr-st')).toBe('x [secret]');
    expect(mk.text('x uvwxyzab-cd')).toBe('x [secret]');
    // a lone CR separates lines too
    const cr = secretMasker(['A'], { A: 'first-line-of-it\rsecond-line-of-it' });
    expect(cr.text('saw second-line-of-it')).toBe('saw [secret]');
  });

  it('each word of 8 bytes or more of a value with spaces is masked on its own', () => {
    const mk = secretMasker(['A'], { A: 'Bearer sk_test_abcdefgh' });
    expect(mk.text('last: sk_test_abcdefgh')).toBe('last: [secret]');
    expect(mk.text('Bearer')).toBe('Bearer');
  });

  it('two values that overlap in the text, neither holding the other, leave nothing of either', () => {
    const mk = secretMasker(['A', 'B'], { A: 'abcdefgh', B: 'ghijklmn' });
    expect(mk.text('x abcdefghijklmn y')).toBe('x [secret] y');
    expect(mk.text('abcdefgh ghijklmn')).toBe('[secret] [secret]');
  });

  it('a value with regular-expression characters is matched as plain text', () => {
    const value = 'a.b*c+d$&(x)';
    const mk = secretMasker(['A'], { A: value });
    expect(mk.text(`x ${value} y`)).toBe('x [secret] y');
    expect(mk.text('x aXb*c+d$&(x) y')).toBe('x aXb*c+d$&(x) y');
  });
});
