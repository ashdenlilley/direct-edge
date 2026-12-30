import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = file => readFileSync(new URL(`../${file}`, import.meta.url), 'utf8');

// Apps compare the npm and Cargo versions to catch a half-finished update.
test('npm, Cargo and the changelog agree on the version', () => {
  const { version } = JSON.parse(read('package.json'));
  assert.equal(read('Cargo.toml').match(/^version = "(.*)"$/m)[1], version);
  assert.equal(read('Cargo.lock').match(/name = "direct-edge"\r?\nversion = "(.*)"/)[1], version);
  assert.equal(read('CHANGELOG.md').match(/^## (\d\S*)/m)[1], version);
});
