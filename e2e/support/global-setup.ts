import fs from 'node:fs';
import { APP_EXE, BRIDGE_EXE } from './app';

export default function globalSetup() {
  for (const exe of [APP_EXE, BRIDGE_EXE]) {
    if (!fs.existsSync(exe)) {
      throw new Error(`${exe} is missing. Build the test copy of the app first: npm run build:app`);
    }
  }
}
