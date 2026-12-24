import { expect, test } from "@playwright/test";

const headers = { "x-disklavier-control": "1" };

test.beforeEach(async ({ request }) => {
  for (const action of ["stop", "clear"]) {
    const response = await request.post("/api/player", {
      headers,
      data: { action },
    });
    expect(response.ok()).toBeTruthy();
  }
});

test("browses the real library and syncs play, next, pause, resume and stop across browsers", async ({
  browser,
  page,
}) => {
  await page.goto("/");
  const second = await browser.newContext({
    baseURL: test.info().project.use.baseURL,
  });
  const observer = await second.newPage();
  try {
    await observer.goto("/");
    const other = observer.getByRole("contentinfo", {
      name: "Playback controls",
    });
    await expect(
      page.getByRole("heading", { name: "Piano Room" }),
    ).toBeVisible();
    await expect(
      page.getByRole("button", { name: /Preview mode/ }),
    ).toBeVisible();
    await page.getByRole("button", { name: "Play selection" }).click();
    await expect(other.getByRole("button", { name: "Pause" })).toBeVisible();
    await expect(
      other.getByRole("button", { name: "Open Now Playing" }),
    ).toContainText(/Nocturne/i);

    await page
      .getByRole("navigation", { name: "Main navigation" })
      .getByRole("button", { name: "Search" })
      .click();
    await page.getByRole("searchbox").fill("bach prelude");
    const rows = page.getByRole("region", { name: "Track results" });
    const add = rows.getByRole("button", { name: /add .* to queue/i }).first();
    await expect(add).toBeEnabled();
    await add.click();
    const transport = page.getByRole("contentinfo", {
      name: "Playback controls",
    });
    await expect(
      transport.getByRole("button", { name: "Open Up Next" }),
    ).toContainText("1");
    await transport
      .getByRole("button", { name: "Play next queued track" })
      .click();
    await expect(
      other.getByRole("button", { name: "Open Now Playing" }),
    ).toContainText(/Prelude/i);

    await transport.getByRole("button", { name: "Pause" }).click();
    await expect(other.getByRole("button", { name: "Resume" })).toBeVisible();
    await transport.getByRole("button", { name: "Resume" }).click();
    await expect(other.getByRole("button", { name: "Pause" })).toBeVisible();
    await transport.getByRole("button", { name: "Stop piano" }).click();
    await expect(
      other.getByRole("button", { name: "Stop piano" }),
    ).toBeDisabled();
  } finally {
    await second.close();
  }
});

test("works at phone width with no third-party requests", async ({ page }) => {
  const offsite: string[] = [];
  const errors: string[] = [];
  page.on("request", (req) => {
    if (
      new URL(req.url()).origin !==
      new URL(test.info().project.use.baseURL!).origin
    )
      offsite.push(req.url());
  });
  page.on("pageerror", (error) => errors.push(error.message));
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto("/");
  const navigation = page.getByRole("navigation", {
    name: "Mobile navigation",
  });
  await expect(navigation).toBeVisible();
  await expect(
    page.getByRole("heading", { name: "Featured collections" }),
  ).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(
    390,
  );
  await navigation.getByRole("button", { name: "Library" }).click();
  await page.getByRole("button", { name: /^Chopin/ }).click();
  await expect(page.getByRole("heading", { name: "Chopin" })).toBeVisible();
  await page
    .getByRole("button", { name: /add .* to queue/i })
    .first()
    .click();
  await page.getByRole("button", { name: "Open Up Next" }).click();
  const queue = page.getByRole("dialog", { name: "Up Next" });
  await expect(queue).toBeVisible();
  await expect(queue.getByText("1 track in queue")).toBeVisible();
  await queue.getByRole("button", { name: /^Remove/ }).click();
  await expect(queue.getByText("Your queue is empty")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(queue).not.toBeVisible();
  await navigation.getByRole("button", { name: "Settings" }).click();
  await expect(page.getByText(/there is no browser audio/)).toBeVisible();
  expect(offsite).toEqual([]);
  expect(errors).toEqual([]);
});

test("rejects commands without control header and reports unknown track IDs", async ({
  request,
}) => {
  expect(
    (await request.post("/api/player", { data: { action: "stop" } })).status(),
  ).toBe(403);
  expect(
    (
      await request.post("/api/player", {
        headers: { ...headers, "sec-fetch-site": "cross-site" },
        data: { action: "stop" },
      })
    ).status(),
  ).toBe(403);
  expect((await request.get("/api/tracks/does-not-exist")).status()).toBe(404);
  expect(
    (
      await request.post("/api/player", {
        headers,
        data: { action: "play", track_id: "does-not-exist" },
      })
    ).status(),
  ).toBe(409);
});

test("a stale queue entry cannot remove a different copy of the same track", async ({
  request,
}) => {
  const library = await (await request.get("/api/tracks?limit=1")).json();
  const data = { action: "enqueue", track_id: library.tracks[0].id };
  const first = await (
    await request.post("/api/player", { headers, data })
  ).json();
  await request.post("/api/player", { headers, data });
  const remove = { action: "remove", entry_id: first.queue[0].id };
  expect(
    (await request.post("/api/player", { headers, data: remove })).ok(),
  ).toBeTruthy();
  expect(
    (await request.post("/api/player", { headers, data: remove })).status(),
  ).toBe(409);
  const state = await (await request.get("/api/player")).json();
  expect(state.queue).toHaveLength(1);
  expect(state.queue[0].id).not.toBe(remove.entry_id);
});
