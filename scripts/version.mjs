// `npm version` runs this twice: before the checks, to require release notes,
// and after it sets the number in package.json, to give Cargo and the changelog
// the same one. See docs/releases.md.
import { execFileSync } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';

const read = file => readFileSync(file, 'utf8');
const run = (command, ...args) => execFileSync(command, args, { stdio: 'inherit' });

const notes = read('CHANGELOG.md');
const heading = /^## Unreleased$/m;
if (!heading.test(notes)) {
  throw Error('Describe the change under "## Unreleased" in CHANGELOG.md first.');
}
if (process.env.npm_lifecycle_event === 'version') {
  const { version } = JSON.parse(read('package.json'));
  const today = new Date().toLocaleDateString('sv'); // 2026-12-31
  writeFileSync('CHANGELOG.md', notes.replace(heading, `## ${version} - ${today}`));
  writeFileSync('Cargo.toml', read('Cargo.toml').replace(/^version = ".*"$/m, `version = "${version}"`));
  // Updates Cargo.lock. `cargo update` can also move other packages.
  run('cargo', 'tree', '--offline', '--depth', '0');
  run('git', 'add', 'CHANGELOG.md', 'Cargo.toml', 'Cargo.lock');
}
