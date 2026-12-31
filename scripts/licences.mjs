// Collects the licences of everything inside the Windows driver program, because
// they have to travel with it. windows/build.ps1 runs this with the output file.
import { execFileSync } from 'node:child_process';
import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';

const run = (command, ...args) =>
  execFileSync(command, args, { encoding: 'utf8', maxBuffer: 2 ** 26 }).trim();
const escape = text => text.replaceAll('&', '&amp;').replaceAll('<', '&lt;');

const { packages } = JSON.parse(run('cargo', 'metadata', '--locked', '--format-version', '1',
  '--filter-platform', 'x86_64-pc-windows-msvc'));
const crates = packages.filter(p => p.source).map(({ name, version, license, manifest_path }) => {
  const folder = dirname(manifest_path);
  const texts = readdirSync(folder)
    .filter(file => /^(licen[cs]e|unlicense|copying|notice)/i.test(file))
    .map(file => readFileSync(join(folder, file), 'utf8'));
  if (!texts.length) throw Error(`${name} has no licence file.`);
  return `<h2>${name} ${version}</h2><p>${license}</p>${texts.map(t => `<pre>${escape(t)}</pre>`).join('')}`;
});

// Rust's own page lists everything in its standard library.
const rust = readFileSync(join(run('rustc', '--print', 'sysroot'), 'share/doc/rust/COPYRIGHT-library.html'), 'utf8');
writeFileSync(process.argv[2], rust.replace('<body>',
  () => `<body><h1>Licences for Direct Edge's Windows driver program</h1>${crates.join('')}`));
