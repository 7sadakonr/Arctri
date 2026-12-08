import { describe, expect, it } from 'vitest';
import { branchFor, randomName, slugify, uniqueName } from './naming';

describe('space naming', () => {
  it('slugifies to a branch-safe name', () => {
    expect(slugify('  Fix the Login Bug!! ')).toBe('fix-the-login-bug');
    expect(slugify('../../etc')).toBe('etc');
    expect(slugify('ทดสอบ')).toBe('');
  });
  it('generates adjective-noun names', () => {
    expect(randomName(() => 0)).toBe('amber-otter');
  });
  it('avoids taken names', () => {
    expect(uniqueName('a', new Set(['a', 'a-2']))).toBe('a-3');
    expect(uniqueName('b', new Set())).toBe('b');
  });
  it('prefixes branches', () => {
    expect(branchFor('x')).toBe('arctri/x');
  });
});
