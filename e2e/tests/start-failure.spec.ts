// When the app can't start, it has to say so: the release build has no console. These tests break the
// data folder, start the real program, and read the message box it puts up and the log it leaves.
import { expect, test } from '@playwright/test';
import { spawn, spawnSync, type ChildProcess } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { APP_EXE } from '../support/app';

test.skip(process.platform !== 'win32', 'reads the message box through Windows UI Automation');

const powershell = (script: string) => spawnSync('powershell', ['-NoProfile', '-Command', script], { encoding: 'utf8' }).stdout ?? '';

/** The titles and texts of the windows of process `pid`. */
const windowTexts = (pid: number) =>
  powershell(`
    Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
    $ae = [System.Windows.Automation.AutomationElement]
    $mine = New-Object System.Windows.Automation.PropertyCondition($ae::ProcessIdProperty, ${pid})
    foreach ($window in $ae::RootElement.FindAll('Children', $mine)) {
      $window.Current.Name
      foreach ($part in $window.FindAll('Descendants', [System.Windows.Automation.Condition]::TrueCondition)) { $part.Current.Name }
    }`);

let proc: ChildProcess | undefined;
let dir = '';

test.beforeEach(() => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), 'mn-fail-'));
});

test.afterEach(() => {
  if (proc?.pid && proc.exitCode === null) spawnSync('taskkill', ['/pid', String(proc.pid), '/t', '/f']);
  fs.rmSync(dir, { recursive: true, force: true });
});

/** Start the app on a broken `home`, read what it says, close the box and wait for it to end. */
async function startAndRead(home: string, expected: string): Promise<string> {
  const temp = path.join(dir, 'temp');
  fs.mkdirSync(temp, { recursive: true });
  const env = {
    ...process.env,
    MALLEABLE_NOTES_HOME: home,
    WEBVIEW2_USER_DATA_FOLDER: path.join(dir, 'webview2'),
    TEMP: temp,
    TMP: temp,
  };
  proc = spawn(APP_EXE, [], { env, stdio: 'ignore' });
  let said = '';
  await expect
    .poll(
      () => {
        if (proc!.exitCode !== null) return `the app ended with code ${proc!.exitCode} and showed nothing`;
        said = windowTexts(proc!.pid!);
        return said;
      },
      { timeout: 30_000, message: 'a message box that says why' },
    )
    .toContain(expected);
  powershell(`(Get-Process -Id ${proc.pid}).CloseMainWindow()`); // the same as its OK button
  await expect.poll(() => proc!.exitCode, { message: 'the app to end once the box is closed' }).toBe(1);
  return said;
}

test('notes that cannot be opened are reported on screen and in the log', async () => {
  const home = path.join(dir, 'home');
  fs.mkdirSync(path.join(home, 'notes.db'), { recursive: true }); // a folder where the database goes

  const said = await startAndRead(home, 'could not start');

  const log = path.join(home, 'app.log');
  expect(said).toContain('opening notes.db');
  expect(said).toContain(log);
  expect(fs.readFileSync(log, 'utf8')).toContain('opening notes.db');
});

test('with no usable data folder the log goes to the temporary folder', async () => {
  const home = path.join(dir, 'home');
  fs.writeFileSync(home, 'a file where the folder should be');

  const said = await startAndRead(home, 'could not start');

  const log = path.join(dir, 'temp', 'malleable-notes.log');
  expect(said).toContain(log);
  expect(fs.readFileSync(log, 'utf8')).toContain('could not start');
});
