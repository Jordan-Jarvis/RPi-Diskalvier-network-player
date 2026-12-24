import { defineConfig, devices } from "@playwright/test";

const port = 18079;
const url = `http://127.0.0.1:${port}`;

export default defineConfig({
  testDir: "./tests",
  workers: 1, // All browsers intentionally share the same queue.
  use: { baseURL: url, ...devices["Desktop Chrome"] },
  webServer: {
    command: `env -u DISKLAVIER_DATABASE_URL -u DISKLAVIER_MIDI_PORT -u DISKLAVIER_ACCESS_KEY ../backend/target/debug/disklavier-player serve --music-root ../music --web-root dist --bind 127.0.0.1:${port}`,
    url: `${url}/health`,
    reuseExistingServer: false,
  },
});
