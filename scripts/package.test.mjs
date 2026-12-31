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

// Apps ship the link, so it can never change. Nothing else notices a wrong one.
test('every download link leads to the file that a release publishes', () => {
  const link = 'https://github.com/ashdenlilley/direct-edge/releases/latest/download/Direct-Edge-Setup.exe';
  for (const file of ['README.md', 'src/windows/controller.rs', 'windows/direct-edge.nsh']) {
    assert.ok(read(file).includes(link), file);
  }
  assert.match(read('windows/setup.nsi'), /^OutFile "\.\.\\dist\\Direct-Edge-Setup\.exe"$/m);
  assert.match(read('.github/workflows/test.yml'), /gh release create "\$TAG" Direct-Edge-Setup\.exe /);
});

test('the driver and the apps agree on the hardware and the interface', () => {
  const inf = read('windows/direct-edge.inf');
  const [, vendor, product] = inf.match(/,USB\\VID_(\w{4})&PID_(\w{4})$/m);
  assert.ok(read('src/windows/controller.rs').includes(`USB\\VID_${vendor}&PID_${product}"`));
  assert.ok(read('windows/setup.nsi').includes(`--hardware-id ${vendor}:${product}`.toLowerCase()));
  const id = inf.match(/DeviceInterfaceGUIDs,0x00010000,"\{(.*)\}"/)[1];
  const used = read('src/windows/winusb.rs').match(/from_u128\(0x(\w+)\)/)[1];
  assert.equal(used.replaceAll('_', ''), id.replaceAll('-', '').toLowerCase());
});
