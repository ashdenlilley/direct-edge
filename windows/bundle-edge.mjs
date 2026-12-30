// Node 22+. Stage the unmodified optional usbipd-win package and its source.
// This step never runs the MSI, imports a driver or changes a USB binding.
import { createHash } from 'node:crypto';
import { mkdir, mkdtemp, readFile, rename, rm, writeFile } from 'node:fs/promises';
import { join, resolve } from 'node:path';

if (process.argv.length !== 3 || !process.argv[2].trim()) {
  throw new Error('Usage: node windows/bundle-edge.mjs <staging-directory>');
}
const stage = resolve(process.argv[2]);
const out = join(stage, 'Edge-Direct');
const upstream = 'https://github.com/dorssel/usbipd-win';
const raw = 'https://raw.githubusercontent.com/dorssel/usbipd-win/v5.3.0';
const zip = (repo, tag) => `https://codeload.github.com/${repo}/zip/refs/tags/${tag}`;
const msi = 'usbipd-win_5.3.0_x64.msi';
// Review each digest before bumping versions. The PowerShell helper pins the
// same installer hash independently and verifies Authenticode before setup.
const files = [
  [
    'usbipd-win-5.3.0-source.zip',
    zip('dorssel/usbipd-win', 'v5.3.0'),
    1348815,
    'ba590c5f73a209683e8285a6fe6ff852f696bd433893cd6081e6d4223c893da4',
  ],
  [
    'COPYING.md',
    `${raw}/COPYING.md`,
    34916,
    '33bc26d4498c183b703d1760ee45b8774d21d6e0178ca393dc715271840c7a21',
  ],
  [
    'VirtualBox-drivers.md',
    `${raw}/Drivers/README.md`,
    557,
    '50e74d938e31fe0fa9c2e7a73d8440bcca8e9668aded2c36b5160ea1aa79863a',
  ],
  [
    'WSL-helpers.md',
    `${raw}/Usbipd/WSL/README.md`,
    428,
    '78cbc7e5d756c6580fafd91fe745c6d93041eae43d3f2890118722340a3483b6',
  ],
  [
    'usbipd-win-wsl-1.3.0-source.zip',
    zip('dorssel/usbipd-win-wsl', 'v1.3.0'),
    16328,
    'c576a2833b74a6a611abdd0a1974748c7d527afb4ea7926f65a00e2abc906217',
  ],
  [
    'usbip-auto-attach-1.2-source.zip',
    zip('andrewleech/usbip-auto-attach', 'v1.2'),
    32955,
    'f7b4aaa574a49d3bb9f180c0807f5581bed466d854adac32cdb8f774e5c421a7',
  ],
  [
    msi,
    `${upstream}/releases/download/v5.3.0/${msi}`,
    4501504,
    '1c984914aec944de19b64eff232421439629699f8138e3ddc29301175bc6d938',
  ],
];

const notice = `Edge Direct  /  Optional Windows x64 software

Read docs/edge-direct.md in the Windows distribution before using the installer.
The MSI installs a USB/IP service, drivers and a local subnet firewall
exception. Keep USB devices unshared until you have reviewed the setup.

usbipd-win 5.3.0
Copyright (C) 2020-2025 Frans van Dorsselaer and contributors.
Distributed unmodified under GNU GPL version 3 only, without warranty.
See COPYING.md for the complete terms. This folder contains the upstream
MSI and original source archive, including build files and license notices.
Release  ${upstream}/releases/tag/v5.3.0
Revision ${upstream}/tree/aa3db8b82c4cb5071fd31bc54211606c70886912

VirtualBox USB drivers 7.2.2
Copyright (C) 2009-2025 Oracle and/or its affiliates.
Driver catalogue notice from Microsoft Corporation.
See VirtualBox-drivers.md and Drivers/x64 in the source archive.
Oracle hosts the matching VirtualBox source archive separately.
https://download.virtualbox.org/virtualbox/7.2.2/VirtualBox-7.2.2.tar.bz2
SHA-256  b0e63bfb855327aecf1122cda33390c33734e5ffed72f123f5edf786a8ce1393
https://download.virtualbox.org/virtualbox/7.2.2/SHA256SUMS

WSL utilities and USB identifiers included upstream
usbipd-win-wsl 1.3.0 by Frans van Dorsselaer
usbip-auto-attach 1.2 by Andrew Leech
See WSL-helpers.md and the two helper source archives in this folder.
The usb.ids database, maintained by Stephen J. Gowdy, is included in
Usbipd.Automation in the usbipd-win source archive.
http://www.linux-usb.org/usb-ids.html

Original downloads
${files.map(([name, url]) => name + '\n' + url).join('\n\n')}
`;

const digest = (data) => createHash('sha256').update(data).digest('hex');
async function getFile([name, url, size, hash]) {
  // A second packaging pass can work offline. Recheck even cached files.
  try {
    const cached = await readFile(join(out, name));
    if (cached.length === size && digest(cached) === hash) return cached;
  } catch (err) {
    if (err.code !== 'ENOENT') throw err;
  }
  const response = await fetch(url, { signal: AbortSignal.timeout(60000) });
  if (!response.ok || !response.url.startsWith('https://')) {
    throw new Error(`Download failed for ${name} (HTTP ${response.status})`);
  }
  const data = Buffer.alloc(size);
  let offset = 0;
  for await (const chunk of response.body) {
    if (offset + chunk.length > size) throw new Error(`Unexpected size for ${name}`);
    data.set(chunk, offset);
    offset += chunk.length;
  }
  if (offset !== size || digest(data) !== hash) throw new Error(`Integrity check failed for ${name}`);
  return data;
}

await mkdir(stage, { recursive: true });
const pending = await mkdtemp(join(stage, '.edge-'));
try {
  for (const file of files) {
    await writeFile(join(pending, file[0]), await getFile(file));
    console.log('Verified', file[0]);
  }
  await writeFile(join(pending, 'NOTICE.txt'), notice);
  const sums = files.map(([name, , , hash]) => `${hash}  ${name}\n`).join('');
  await writeFile(join(pending, 'SHA256SUMS'), sums + digest(notice) + '  NOTICE.txt\n');
  // Publish the installer last, after validating all companion files.
  await mkdir(out, { recursive: true });
  for (const name of ['NOTICE.txt', 'SHA256SUMS', ...files.map(([file]) => file)]) {
    await rename(join(pending, name), join(out, name));
  }
  console.log('Staged Edge Direct at', out);
} finally {
  await rm(pending, { recursive: true, force: true });
}
