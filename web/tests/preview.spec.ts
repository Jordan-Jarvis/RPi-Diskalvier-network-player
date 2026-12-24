import {
  expect,
  test,
  type APIRequestContext,
  type Page,
} from "@playwright/test";

const headers = { "x-disklavier-control": "1" };

const password = "local test piano password";

async function signIn(page: Page) {
  const settings = page
    .getByRole("navigation", { name: "Session" })
    .getByRole("button", { name: "Settings" });
  await settings.click();
  await page.getByLabel("Player password").fill(password);
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  await expect(page.getByRole("button", { name: "Sign out" })).toBeVisible();
}

test.beforeAll(async ({ request }) => {
  expect(
    (
      await request.post("/api/player", { headers, data: { action: "stop" } })
    ).status(),
  ).toBe(401);
  expect(
    (
      await request.post("/api/auth/setup", {
        headers: { ...headers, host: "piano.invalid" },
        data: { password },
      })
    ).status(),
  ).toBe(403);
  const setup = await request.post("/api/auth/setup", {
    headers,
    data: { password },
  });
  expect([200, 409]).toContain(setup.status());
});

test.beforeEach(async ({ request }) => {
  expect(
    (
      await request.post("/api/auth/login", { headers, data: { password } })
    ).ok(),
  ).toBeTruthy();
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
  await signIn(page);
  await page
    .getByRole("navigation", { name: "Main navigation" })
    .getByRole("button", { name: "Home" })
    .click();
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
    await page.getByRole("button", { name: "Play nocturnes" }).click();
    await expect(other.getByRole("button", { name: "Pause" })).toBeVisible();
    await expect(
      other.getByRole("button", { name: "Open Now Playing" }),
    ).toContainText(/Nocturne/i);
    // Play nocturnes queues the rest of them; start this check from an empty queue.
    const cleared = await page.evaluate(async () =>
      (
        await fetch("/api/player", {
          method: "POST",
          headers: { "content-type": "application/json", "x-disklavier-control": "1" },
          body: JSON.stringify({ action: "clear" }),
        })
      ).status,
    );
    expect(cleared).toBe(200);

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
  await page.goto("/");
  await signIn(page);
  await page
    .getByRole("navigation", { name: "Main navigation" })
    .getByRole("button", { name: "Home" })
    .click();
  await page.setViewportSize({ width: 390, height: 844 });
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

type Listed = { id: string; name: string; track_count: number };
type QueueState = {
  status: string;
  track: { id: string } | null;
  queue: { track: { id: string } }[];
  queue_total: number;
};

const playerState = async (request: APIRequestContext) =>
  (await (await request.get("/api/player")).json()) as QueueState;
const queuedIds = (state: QueueState) => state.queue.map((e) => e.track.id);

// A collection small enough that Up Next can list all of it, with its tracks in page order.
async function collectionToPlay(request: APIRequestContext) {
  const all = (await (
    await request.get("/api/collections")
  ).json()) as Listed[];
  const target =
    all.find((c) => c.name === "Christmas" && c.track_count <= 100) ??
    all.find((c) => c.track_count >= 10 && c.track_count <= 100);
  expect(target).toBeTruthy();
  const ids: string[] = [];
  for (let offset = 0; offset < target!.track_count; offset += 100) {
    const url = `/api/tracks?collection=${encodeURIComponent(target!.id)}&limit=100&offset=${offset}`;
    const batch = await (await request.get(url)).json();
    ids.push(...batch.tracks.map((t: { id: string }) => t.id));
  }
  expect(ids).toHaveLength(target!.track_count);
  return { target: target!, ids, all };
}

async function openLibrary(page: Page) {
  await page.goto("/");
  await signIn(page);
  await page
    .getByRole("navigation", { name: "Main navigation" })
    .getByRole("button", { name: "Library" })
    .click();
}

test("Play all queues a whole collection in order and Shuffle mixes it, from the collection page", async ({
  page,
  request,
}) => {
  const { target, ids } = await collectionToPlay(request);
  await openLibrary(page);
  await page
    .getByRole("button", { name: new RegExp(`^${target.name}`) })
    .click();
  await expect(page.getByRole("heading", { name: target.name })).toBeVisible();

  await page
    .getByRole("button", { name: `Play all ${target.name}`, exact: true })
    .click();
  await expect(
    page
      .locator(".toast")
      .getByText(`Playing ${target.name} · ${ids.length} tracks`),
  ).toBeVisible();
  let state = await playerState(request);
  expect(state.status).toBe("playing");
  expect(state.track?.id).toBe(ids[0]);
  expect(queuedIds(state)).toEqual(ids.slice(1));
  expect(state.queue_total).toBe(ids.length - 1);
  await expect(
    page.getByRole("button", { name: "Open Up Next" }),
  ).toContainText(String(ids.length - 1));

  const inOrder = queuedIds(state).join();
  await page
    .getByRole("button", { name: `Shuffle ${target.name}`, exact: true })
    .click();
  await expect
    .poll(async () => queuedIds(await playerState(request)).join())
    .not.toBe(inOrder);
  state = await playerState(request);
  const mixed = [state.track!.id, ...queuedIds(state)];
  expect([...mixed].sort()).toEqual([...ids].sort());
  expect(mixed).not.toEqual(ids);
  expect(state.status).toBe("playing");

  // The queue is shown in the drawer, and Clear empties it.
  await page.getByRole("button", { name: "Open Up Next" }).click();
  const queue = page.getByRole("dialog", { name: "Up Next" });
  await expect(
    queue.getByText(`${ids.length - 1} tracks in queue`),
  ).toBeVisible();
  await queue.getByRole("button", { name: "Clear queue" }).click();
  await expect(queue.getByText("Your queue is empty")).toBeVisible();
});

test("every collection card has Play all and Shuffle", async ({
  page,
  request,
}) => {
  const { target, ids, all } = await collectionToPlay(request);
  await openLibrary(page);
  await expect(page.getByRole("button", { name: /^Play all / })).toHaveCount(
    all.length,
  );
  await expect(page.getByRole("button", { name: /^Shuffle / })).toHaveCount(
    all.length,
  );

  await page
    .getByRole("button", { name: `Play all ${target.name}`, exact: true })
    .click();
  await expect
    .poll(async () => (await playerState(request)).track?.id)
    .toBe(ids[0]);
  expect((await playerState(request)).queue_total).toBe(ids.length - 1);

  await page
    .getByRole("button", { name: `Shuffle ${target.name}`, exact: true })
    .click();
  await expect
    .poll(async () => queuedIds(await playerState(request)).join())
    .not.toBe(ids.slice(1).join());
  const state = await playerState(request);
  expect([state.track!.id, ...queuedIds(state)].sort()).toEqual(
    [...ids].sort(),
  );

  // The Home page cards offer the same buttons.
  await page
    .getByRole("navigation", { name: "Main navigation" })
    .getByRole("button", { name: "Home" })
    .click();
  await expect(
    page.getByRole("button", { name: /^Play all / }).first(),
  ).toBeVisible();
  await expect(
    page.getByRole("button", { name: /^Shuffle / }).first(),
  ).toBeVisible();
});

test("search results can be played all at once or shuffled", async ({
  page,
  request,
}) => {
  const search = "/api/tracks?q=bach%20prelude&limit=1";
  const found = await (await request.get(search)).json();
  expect(found.total).toBeGreaterThan(2);
  await page.goto("/");
  await signIn(page);
  await page
    .getByRole("navigation", { name: "Main navigation" })
    .getByRole("button", { name: "Search" })
    .click();
  await page.getByRole("searchbox").fill("bach prelude");
  await page
    .getByRole("button", {
      name: "Play all results for “bach prelude”",
      exact: true,
    })
    .click();
  await expect
    .poll(async () => (await playerState(request)).queue_total)
    .toBe(found.total - 1);
  expect((await playerState(request)).track?.id).toBe(found.tracks[0].id);

  const before = queuedIds(await playerState(request)).join();
  await page
    .getByRole("button", {
      name: "Shuffle results for “bach prelude”",
      exact: true,
    })
    .click();
  await expect
    .poll(async () => queuedIds(await playerState(request)).join())
    .not.toBe(before);
  expect((await playerState(request)).queue_total).toBe(found.total - 1);

  // With nothing typed, Shuffle covers the whole library.
  await page.getByRole("searchbox").fill("");
  await page
    .getByRole("button", {
      name: "Shuffle all tracks in the library",
      exact: true,
    })
    .click();
  const library = await (await request.get("/api/library")).json();
  await expect
    .poll(async () => (await playerState(request)).queue_total)
    .toBe(library.track_count - 1);
});

test("collection buttons fit a phone screen", async ({ page, request }) => {
  const { target } = await collectionToPlay(request);
  await page.goto("/");
  await signIn(page);
  await page.setViewportSize({ width: 390, height: 844 });
  const navigation = page.getByRole("navigation", {
    name: "Mobile navigation",
  });
  await navigation.getByRole("button", { name: "Library" }).click();

  const cardPlay = page.getByRole("button", {
    name: `Play all ${target.name}`,
    exact: true,
  });
  await cardPlay.scrollIntoViewIfNeeded();
  const small = (await cardPlay.boundingBox())!;
  expect(small.width).toBeGreaterThanOrEqual(40);
  expect(small.x + small.width).toBeLessThanOrEqual(390);
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(
    390,
  );

  await page
    .getByRole("button", { name: new RegExp(`^${target.name}`) })
    .click();
  for (const name of [`Play all ${target.name}`, `Shuffle ${target.name}`]) {
    const button = page.getByRole("button", { name, exact: true });
    await expect(button).toBeVisible();
    const box = (await button.boundingBox())!;
    expect(box.height).toBeGreaterThanOrEqual(44);
    expect(box.x).toBeGreaterThanOrEqual(0);
    expect(box.x + box.width).toBeLessThanOrEqual(390);
  }
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(
    390,
  );
});

test("play_all needs a login and rejects unknown collections and long searches", async ({
  request,
  playwright,
}) => {
  const missing = await request.post("/api/player", {
    headers,
    data: { action: "play_all", collection: "folder-nope", shuffle: true },
  });
  expect(missing.status()).toBe(409);
  expect((await missing.json()).error).toMatch(/no longer available/);
  const long = await request.post("/api/player", {
    headers,
    data: { action: "play_all", q: "x".repeat(121) },
  });
  expect(long.status()).toBe(409);
  const anonymous = await playwright.request.newContext({
    baseURL: test.info().project.use.baseURL,
  });
  try {
    const refused = await anonymous.post("/api/player", {
      headers,
      data: { action: "play_all", shuffle: true },
    });
    expect(refused.status()).toBe(401);
  } finally {
    await anonymous.dispose();
  }
  expect((await playerState(request)).queue_total).toBe(0);
});

test("a signed-out visitor gets a Sign in button and can list skipped files", async ({
  page,
}) => {
  await page.goto("/");
  await page.getByRole("banner").getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByRole("heading", { name: "Settings" })).toBeVisible();
  await expect(page.getByLabel("Player password")).toBeFocused();
  // Index problems are a disclosure, loaded only when opened.
  await page.getByText(/^3 files skipped/).click();
  await expect(page.getByText("empty.mid")).toBeVisible();
  await expect(page.getByText("legacy reset fixture; not listed as a track")).toBeVisible();
});

test("syncs independent sliders and revokes other sessions on password change", async ({
  page,
  request,
}) => {
  await page.goto("/");
  await signIn(page);
  const acoustic = page.getByRole("slider", { name: /Acoustic piano/ });
  const generated = page.getByRole("slider", { name: /Generated sounds/ });
  await acoustic.focus();
  await acoustic.press("Home");
  await expect
    .poll(
      async () =>
        (await (await request.get("/api/player")).json()).volume.acoustic,
    )
    .toBe(25);
  await expect(acoustic).toHaveValue("25");
  await expect(generated).toHaveValue("100");
  await expect(generated).toBeEnabled();
  await generated.focus();
  await generated.press("Home");
  await expect
    .poll(async () => (await (await request.get("/api/player")).json()).volume)
    .toEqual({ acoustic: 25, generated: 0 });
  await page.getByRole("button", { name: "Change password" }).click();
  await page.getByLabel("Current password").fill(password);
  await page
    .getByLabel("New player password")
    .fill("different local test password");
  await page
    .getByLabel("Confirm password")
    .fill("different local test password");
  await page
    .getByRole("button", { name: "Change password", exact: true })
    .click();
  await expect(page.getByText(/other browsers were signed out/)).toBeVisible();
  expect(
    (
      await request.post("/api/player", { headers, data: { action: "stop" } })
    ).status(),
  ).toBe(401);
  await page.getByRole("button", { name: "Sign out" }).click();
  await expect(acoustic).toBeDisabled();
});
