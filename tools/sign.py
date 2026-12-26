#!/usr/bin/env python3
"""Sign locally built APKs in a temporary, offline ARM64 guest. Never run in CI."""
import argparse
from hashlib import sha256
import os
from pathlib import Path
import shutil
import tempfile

import build
import ci

ROOT = build.BASE
SIGNED = ROOT / 'dist' / 'signed'


def sign(guest, data, key):
    guest.run('cat > /tmp/apkroot/package.apk', data)
    # Only apk adbsign receives the key, via stdin and a temporary file on
    # guest tmpfs. The OpenWrt package manager independently verifies trust.
    guest.run('''set -eu
        cd /tmp/apkroot
        umask 077
        trap "rm -f signer.key" EXIT
        cat >signer.key
        chroot /tmp/apkroot /sbin/apk adbsign --allow-untrusted --sign-key /signer.key /package.apk
        rm -f signer.key
        chroot /tmp/apkroot /sbin/apk --keys-dir /keys verify /package.apk
        apk --keys-dir /tmp/apkroot/keys verify /tmp/apkroot/package.apk
    ''', key.read_bytes())
    return guest.run('cat /tmp/apkroot/package.apk')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--qemu', default='qemu-system-aarch64')
    parser.add_argument('--cache', type=Path, default=ROOT / '.work' / 'cache')
    parser.add_argument('--key-dir', type=Path, default=Path.home() / '.config' / 'wrt-proxy' / 'signing')
    args = parser.parse_args()
    if os.environ.get('CI') or not shutil.which(args.qemu):
        raise SystemExit('Use a trusted local machine with QEMU installed.')
    private = args.key_dir / 'phoneproxy.key'
    public = args.key_dir / 'phoneproxy.pem'
    if (private.is_symlink() or not private.is_file() or private.stat().st_mode & 0o077
            or private.stat().st_uid != os.getuid() or private.resolve().is_relative_to(ROOT)):
        raise SystemExit('Use your own private key outside the checkout with mode 0600.')
    pem = public.read_bytes()
    if b'PRIVATE KEY' in pem or not pem.startswith(b'-----BEGIN PUBLIC KEY-----'):
        raise SystemExit('Expected a public key in phoneproxy.pem')
    # Never download inputs while signing. Require the verified build cache.
    _, kernel, rootfs = ci.FIRMWARE['25']
    for filename, expected in [('25-generic-kernel.bin', kernel),
                               ('25-generic-ext4-rootfs.img.gz', rootfs),
                               ('alpine.tar.gz', ci.ALPINE_SHA)]:
        if ci.sha(args.cache / filename) != expected:
            raise SystemExit('Unverified VM image. Run tools/ci.py first.')
    manifest = {path: digest for digest, path in
                (line.split() for line in (ROOT/'dist/SHA256SUMS').read_text().splitlines())}
    packages = {}
    for variant in ('lite', 'arm64'):
        path = f'{variant}/{build.PACKAGE}-{build.VERSION}.apk'
        data = (ROOT / 'dist' / path).read_bytes()
        if sha256(data).hexdigest() != manifest.get(path):
            raise SystemExit('Local package does not match the tested build')
        packages[f'{build.PACKAGE}-{variant}-signed-{build.VERSION}.apk'] = data
    SIGNED.mkdir(exist_ok=True)
    if (SIGNED/'wrt-proxy.pem').exists() and (SIGNED/'wrt-proxy.pem').read_bytes() != pem:
        raise SystemExit('This output directory already uses a different signing key.')
    with tempfile.TemporaryDirectory(dir=SIGNED) as tmp:
        stage = Path(tmp)
        (stage/'wrt-proxy.pem').write_bytes(pem)
        with ci.boot('25', args) as guest:
            guest.prepare(args.cache/'alpine.tar.gz')
            guest.run('mkdir -p /tmp/apkroot/keys; cat >/tmp/apkroot/keys/wrt-proxy.pem', pem)
            for name, data in packages.items():
                (stage/name).write_bytes(sign(guest, data, private))
                print('Signed and verified', name, flush=True)
        names = [*packages, 'wrt-proxy.pem']
        hashes = [f'{ci.sha(stage/name)}  {name}\n' for name in names]
        (stage/'SHA256SUMS').write_text(''.join(hashes))
        for name in [*names, 'SHA256SUMS']:
            (stage/name).replace(SIGNED/name)


if __name__ == '__main__':
    main()
