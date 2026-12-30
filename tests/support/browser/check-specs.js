import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';

const TESTS = join(import.meta.dirname, '..', '..');

// The host fixture itself, and this list.
const EXEMPT = ['test.js', 'check-specs.js'].map((name) => join(import.meta.dirname, name));

// The host fixture does not cover these, except page.request and context.request, which it guards
// and this list backs up.
const BANNED = [
  ['request.newContext', /\brequest\s*\.\s*newContext\b/],
  ['page.request', /\bpage\s*\.\s*request\b/],
  ['context.request', /\bcontext\s*(\(\s*\)\s*)?\.\s*request\b/],
  ['browser.newContext', /\bbrowser\s*\.\s*newContext\b/],
  ['browser.newPage', /\bbrowser\s*\.\s*newPage\b/],
  // A wrong answer would pass, at once or on a second try.
  ['test.fail', /\btest\s*\.\s*fail\b/],
  ['retries', /\bretries\b/],
  ['an import from Playwright itself', /['"](@playwright\/test|playwright(-core)?)['"]/],
];

/** Throws if a test or helper goes around the host fixture in `test.js`, or hides a failure. */
export function checkSpecs() {
  const faults = [];
  for (const folder of ['pages', 'system', 'support/browser']) {
    const files = readdirSync(join(TESTS, folder), { recursive: true })
      .map((name) => join(TESTS, folder, name))
      .filter((path) => /\.[cm]?[jt]sx?$/.test(path) && !EXEMPT.includes(path));
    for (const path of files) {
      const text = readFileSync(path, 'utf8');
      for (const [name, pattern] of BANNED) {
        if (pattern.test(text)) faults.push(`${path}: ${name}`);
      }
    }
  }
  if (faults.length > 0) {
    throw new Error('Use test, page, context and request from support/browser/test.js, and let a ' +
      `failing test fail. Not allowed:\n${faults.join('\n')}`);
  }
}
