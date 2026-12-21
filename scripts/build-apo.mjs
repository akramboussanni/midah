// Builds Midah's Windows microphone effect and puts it where the installer picks it up.
import { execSync } from 'node:child_process';
import { copyFileSync, mkdirSync } from 'node:fs';

if (process.platform !== 'win32') {
  console.log('build:apo: skipped (Windows only)');
  process.exit(0);
}
execSync('cargo build -p midah-apo --release', { stdio: 'inherit' });
mkdirSync('resources', { recursive: true });
copyFileSync('target/release/midah_apo.dll', 'resources/midah_apo.dll');
console.log('build:apo: resources/midah_apo.dll');
