import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { defineConfig, devices } from "@playwright/test";
import { smf } from "./tests/fixtures";

const playerUrl = "http://127.0.0.1:18079";
const libraryUrl = "http://127.0.0.1:18081";

// Workers load this file too; only the process that starts the servers makes the scratch files.
const worker = !!process.env.TEST_WORKER_INDEX;
const scratch = worker
  ? tmpdir()
  : mkdtempSync(join(tmpdir(), "disklavier-test-"));
if (!worker) {
  process.once("exit", () => rmSync(scratch, { recursive: true, force: true }));
  // A small throwaway library for the tests that add, move and rename songs.
  const library = join(scratch, "library");
  const songs: Record<string, [string, number][]> = {
    Carols: [
      ["Silent Night.mid", 60],
      ["Jingle Bells.mid", 62],
    ],
    Jazz: [["Autumn Leaves.mid", 64]],
  };
  for (const [folder, files] of Object.entries(songs)) {
    mkdirSync(join(library, folder), { recursive: true });
    for (const [name, note] of files)
      writeFileSync(join(library, folder, name), smf(note));
  }
  process.env.DISKLAVIER_TEST_LIBRARY = library;
}

const server = (name: string, music: string, port: number) => ({
  command: `env -u DISKLAVIER_DATABASE_URL -u DISKLAVIER_MIDI_PORT -u DISKLAVIER_MIDI_PORT_PREFIX DISKLAVIER_STATE_DIR="${join(scratch, name)}" ../backend/target/debug/disklavier-player serve --music-root "${music}" --web-root dist --bind 127.0.0.1:${port}`,
  url: `http://127.0.0.1:${port}/health`,
  reuseExistingServer: false,
});

export default defineConfig({
  testDir: "./tests",
  workers: 1, // All browsers intentionally share the same queue.
  projects: [
    {
      name: "player",
      testMatch: /preview\.spec\.ts/,
      use: { ...devices["Desktop Chrome"], baseURL: playerUrl },
    },
    {
      // Changes a scratch copy of the library, never the music folder in the repository.
      name: "library",
      testMatch: /library\.spec\.ts/,
      use: { ...devices["Desktop Chrome"], baseURL: libraryUrl },
    },
  ],
  webServer: [
    server("player-state", "../music", 18079),
    server("library-state", join(scratch, "library"), 18081),
  ],
});
