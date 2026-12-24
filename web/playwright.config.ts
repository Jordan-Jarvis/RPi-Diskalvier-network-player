import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { defineConfig, devices } from "@playwright/test";

const port = 18079;
const url = `http://127.0.0.1:${port}`;

const state = process.env.TEST_WORKER_INDEX ? tmpdir() : mkdtempSync(join(tmpdir(), "disklavier-test-"));
if (!process.env.TEST_WORKER_INDEX) process.once("exit", () => rmSync(state, { recursive: true, force: true }));

export default defineConfig({
  testDir: "./tests",
  workers: 1, // All browsers intentionally share the same queue.
  use: { baseURL: url, ...devices["Desktop Chrome"] },
  webServer: {
    command: `env -u DISKLAVIER_DATABASE_URL -u DISKLAVIER_MIDI_PORT DISKLAVIER_STATE_DIR="${state}" ../backend/target/debug/disklavier-player serve --music-root ../music --web-root dist --bind 127.0.0.1:${port}`,
    url: `${url}/health`,
    reuseExistingServer: false,
  },
});
