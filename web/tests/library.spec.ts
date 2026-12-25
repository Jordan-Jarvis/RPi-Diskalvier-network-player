import { existsSync, readdirSync } from "node:fs";
import { connect } from "node:net";
import { join } from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { controlHeaders as headers, signIn as signInTo, smf } from "./fixtures";

const password = "library test password";
const library = () => process.env.DISKLAVIER_TEST_LIBRARY!;
const folder = (name: string) => join(library(), name);
const files = (name: string) => readdirSync(folder(name)).sort();
const signIn = (page: Page) => signInTo(page, password);
const midi = (name: string, note: number, mimeType = "audio/midi") => ({
  name,
  mimeType,
  buffer: smf(note),
});

const mainNav = (page: Page) =>
  page.getByRole("navigation", { name: "Main navigation" });
async function openLibrary(page: Page) {
  await page.goto("/");
  await signIn(page);
  await mainNav(page).getByRole("button", { name: "Library" }).click();
}
const panel = (page: Page, name: string) => page.getByRole("dialog", { name });
const toast = (page: Page) => page.locator(".toast");
const collections = async (
  request: import("@playwright/test").APIRequestContext,
) =>
  (await (await request.get("/api/collections")).json()) as {
    id: string;
    name: string;
    track_count: number;
  }[];

// These steps build on one another, so they run in order.
test.describe.configure({ mode: "serial" });

test.beforeAll(async ({ request }) => {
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
});

test("changing the library needs a login", async ({ request, playwright }) => {
  const anonymous = await playwright.request.newContext({
    baseURL: test.info().project.use.baseURL,
  });
  try {
    const [carols] = await collections(request);
    const body = smf(70);
    for (const response of await Promise.all([
      anonymous.post("/api/library/collections", {
        headers,
        data: { name: "Nope" },
      }),
      anonymous.post(`/api/library/upload?collection=${carols.id}&name=x.mid`, {
        headers,
        data: body,
      }),
      anonymous.post(`/api/library/collections/${carols.id}/rename`, {
        headers,
        data: { name: "Nope" },
      }),
      anonymous.post("/api/library/tracks/file-x/move", {
        headers,
        data: { collection: carols.id },
      }),
      anonymous.delete(`/api/library/collections/${carols.id}`, { headers }),
    ]))
      expect(response.status()).toBe(401);
  } finally {
    await anonymous.dispose();
  }
  // A signed-in browser still needs the control header, so another site can't act for it.
  const response = await request.post("/api/library/collections", {
    data: { name: "Nope" },
  });
  expect(response.status()).toBe(403);
  expect(readdirSync(library()).sort()).toEqual(["Carols", "Jazz"]);
});

test("someone who is not signed in is refused before an upload is even sent", async ({
  request,
}) => {
  // Promise 8 MB but send only 1 KB: a server that read the body first would keep waiting.
  const [carols] = await collections(request);
  const url = new URL(test.info().project.use.baseURL!);
  const answer = await new Promise<string>((resolve, reject) => {
    const socket = connect(Number(url.port), url.hostname, () => {
      socket.write(
        `POST /api/library/upload?collection=${carols.id}&name=big.mid HTTP/1.1\r\n` +
          `Host: ${url.host}\r\nx-disklavier-control: 1\r\n` +
          "content-type: application/octet-stream\r\nContent-Length: 8000000\r\n\r\n",
      );
      socket.write(Buffer.alloc(1024));
    });
    socket.setTimeout(3000, () => {
      socket.destroy();
      reject(new Error("the server is waiting for the upload body"));
    });
    socket.once("data", (chunk) => {
      resolve(chunk.toString().split("\r\n")[0]);
      socket.destroy();
    });
    socket.on("error", reject);
  });
  expect(answer).toContain("401");
});

test("a new collection can be made, filled from this device and played", async ({
  page,
  request,
}) => {
  await openLibrary(page);
  await page.getByRole("button", { name: "New collection" }).click();
  const form = panel(page, "New collection");
  await form.getByLabel("Collection name").fill("  Party   Mix ");
  await form.getByRole("button", { name: "Create collection" }).click();

  // It opens, empty, ready to fill.
  await expect(page.getByRole("heading", { name: "Party Mix" })).toBeVisible();
  await expect(toast(page)).toContainText("Created Party Mix");
  await expect(page.getByText("This collection is empty")).toBeVisible();
  await expect(
    page.getByRole("button", { name: "Play all Party Mix", exact: true }),
  ).toBeDisabled();
  expect(existsSync(folder("Party Mix"))).toBeTruthy();

  await page.getByRole("button", { name: "Add MIDI files" }).first().click();
  const upload = panel(page, "Add MIDI files");
  await expect(upload.getByLabel("Add to")).toHaveValue(/.+/);
  await expect(upload.getByLabel("Add to")).toContainText("Party Mix");
  await upload.locator('input[type="file"]').setInputFiles([
    midi("Silent Night.mid", 71),
    midi("Jingle Bells.midi", 72, "audio/x-midi"),
    {
      name: "notes.txt",
      mimeType: "text/plain",
      buffer: Buffer.from("hello"),
    },
    {
      name: "broken.mid",
      mimeType: "audio/midi",
      buffer: Buffer.from("not midi"),
    },
  ]);
  const list = upload.getByRole("list", { name: "Selected files" });
  await expect(list.getByRole("listitem")).toHaveCount(4);
  await expect(
    list.getByText("Only .mid and .midi files can be added."),
  ).toBeVisible();
  await upload.getByRole("button", { name: "Add 3 files" }).click();
  await expect(upload.locator(".upload-summary")).toHaveText(
    "2 added · 2 not added",
  );
  await expect(
    list.getByText("doesn't look like a valid MIDI file"),
  ).toBeVisible();
  expect(files("Party Mix")).toEqual(["Jingle Bells.mid", "Silent Night.mid"]);

  // The same file again is recognised, and nothing is saved twice.
  await upload.getByRole("button", { name: "Clear list" }).click();
  await upload
    .locator('input[type="file"]')
    .setInputFiles(midi("Silent Night.mid", 71));
  await upload.getByRole("button", { name: "Add 1 file" }).click();
  await expect(upload.locator(".upload-summary")).toHaveText(
    "1 already in the library",
  );
  expect(files("Party Mix")).toEqual(["Jingle Bells.mid", "Silent Night.mid"]);

  await upload.getByRole("button", { name: "View collection" }).click();
  await expect(panel(page, "Add MIDI files")).toBeHidden();
  const rows = page.getByRole("region", { name: "Track results" });
  await expect(rows.getByText("Silent Night")).toBeVisible();
  await expect(rows.getByText("Jingle Bells")).toBeVisible();
  await expect(page.getByText("2 tracks · MIDI collection")).toBeVisible();

  // Songs from this device play like any other.
  await page
    .getByRole("button", { name: "Play all Party Mix", exact: true })
    .click();
  await expect
    .poll(
      async () => (await (await request.get("/api/player")).json()).queue_total,
    )
    .toBe(1);
  const all = await collections(request);
  expect(all.find((c) => c.name === "Party Mix")?.track_count).toBe(2);
});

test("a song can be moved to another collection", async ({ page, request }) => {
  await openLibrary(page);
  await page.getByRole("button", { name: /^Party Mix/ }).click();
  await page
    .getByRole("button", { name: "More actions for Silent Night" })
    .click();
  await page
    .getByRole("menuitem", { name: "Move to another collection" })
    .click();
  const form = panel(page, "Move song");
  await expect(form.getByText("Now in Party Mix")).toBeVisible();
  await form.getByLabel("Move to").selectOption({ label: "Jazz (1)" });
  await form.getByRole("button", { name: "Move song" }).click();

  await expect(toast(page)).toContainText("Moved Silent Night to Jazz.");
  await expect(page.getByText("1 track · MIDI collection")).toBeVisible();
  expect(files("Party Mix")).toEqual(["Jingle Bells.mid"]);
  expect(files("Jazz")).toEqual(["Autumn Leaves.mid", "Silent Night.mid"]);
  const all = await collections(request);
  expect(all.find((c) => c.name === "Jazz")?.track_count).toBe(2);
  expect(all.find((c) => c.name === "Party Mix")?.track_count).toBe(1);
});

test("collections can be renamed, and only empty ones deleted", async ({
  page,
  request,
}) => {
  await openLibrary(page);
  await page.getByRole("button", { name: /^Party Mix/ }).click();
  await page.getByRole("button", { name: "Collection options" }).click();
  await page.getByRole("menuitem", { name: "Rename or delete" }).click();
  const form = panel(page, "Rename collection");
  // A name that is taken is refused and nothing changes.
  await form.getByLabel("Collection name").fill("carols");
  await form.getByRole("button", { name: "Save name" }).click();
  await expect(form.getByRole("alert")).toContainText(
    "already a collection with that name",
  );
  expect(existsSync(folder("Party Mix"))).toBeTruthy();
  // A collection that has songs cannot be deleted from here.
  await expect(
    form.getByRole("button", { name: "Delete collection" }),
  ).toHaveCount(0);

  await form.getByLabel("Collection name").fill("Dinner Party");
  await form.getByRole("button", { name: "Save name" }).click();
  await expect(
    page.getByRole("heading", { name: "Dinner Party" }),
  ).toBeVisible();
  await expect(toast(page)).toContainText("Renamed to Dinner Party.");
  expect(existsSync(folder("Party Mix"))).toBeFalsy();
  expect(files("Dinner Party")).toEqual(["Jingle Bells.mid"]);
  // Its songs and the play buttons follow the new name.
  await expect(
    page.getByRole("button", { name: "Play all Dinner Party", exact: true }),
  ).toBeEnabled();
  expect((await collections(request)).map((c) => c.name)).toContain(
    "Dinner Party",
  );

  // An empty collection can be deleted after a confirmation.
  await page.getByRole("button", { name: "Your library" }).click();
  await page.getByRole("button", { name: "New collection" }).click();
  await panel(page, "New collection")
    .getByLabel("Collection name")
    .fill("Scratch");
  await panel(page, "New collection")
    .getByRole("button", { name: "Create collection" })
    .click();
  await expect(page.getByRole("heading", { name: "Scratch" })).toBeVisible();
  await page.getByRole("button", { name: "Collection options" }).click();
  await page.getByRole("menuitem", { name: "Rename or delete" }).click();
  const scratch = panel(page, "Rename collection");
  await scratch.getByRole("button", { name: "Delete collection" }).click();
  await scratch.getByRole("button", { name: "Keep it" }).click();
  expect(existsSync(folder("Scratch"))).toBeTruthy();
  await scratch.getByRole("button", { name: "Delete collection" }).click();
  await scratch.getByRole("button", { name: "Yes, delete Scratch" }).click();
  await expect(toast(page)).toContainText("Collection deleted.");
  await expect(
    page.getByRole("heading", { name: "Your library" }),
  ).toBeVisible();
  expect(existsSync(folder("Scratch"))).toBeFalsy();
  expect((await collections(request)).map((c) => c.name)).not.toContain(
    "Scratch",
  );
});

test("a song can be added to a brand-new collection in one step", async ({
  page,
  request,
}) => {
  await openLibrary(page);
  await page.getByRole("button", { name: "Upload MIDI" }).click();
  const upload = panel(page, "Add MIDI files");
  // From the library page nothing is chosen for you, so a song can't land somewhere by accident.
  await expect(upload.getByLabel("Add to")).toHaveValue("");
  await upload
    .locator('input[type="file"]')
    .setInputFiles(midi("Moonlight.mid", 75));
  await expect(
    upload.getByRole("button", { name: "Add 1 file" }),
  ).toBeDisabled();
  await upload.getByLabel("Add to").selectOption({ label: "New collection…" });
  // The new name is required before anything is added.
  await expect(
    upload.getByRole("button", { name: "Add 1 file" }),
  ).toBeDisabled();
  await upload.getByLabel("New collection name").fill("Sonatas");
  await upload.getByRole("button", { name: "Add 1 file" }).click();
  await expect(upload.locator(".upload-summary")).toHaveText("1 added");
  expect(files("Sonatas")).toEqual(["Moonlight.mid"]);
  expect(
    (await collections(request)).find((c) => c.name === "Sonatas")?.track_count,
  ).toBe(1);
});

test("other devices see library changes without reloading", async ({
  page,
  browser,
  request,
}) => {
  const observer = await browser.newContext({
    baseURL: test.info().project.use.baseURL,
  });
  try {
    const watcher = await observer.newPage();
    await watcher.goto("/");
    await watcher
      .getByRole("navigation", { name: "Main navigation" })
      .getByRole("button", { name: "Library" })
      .click();
    await expect(
      watcher.getByRole("button", { name: "Play all Carols", exact: true }),
    ).toBeVisible();
    await expect(
      watcher.getByRole("button", { name: "Play all Shared Mix", exact: true }),
    ).toHaveCount(0);

    await openLibrary(page);
    await page.getByRole("button", { name: "New collection" }).click();
    await panel(page, "New collection")
      .getByLabel("Collection name")
      .fill("Shared Mix");
    await panel(page, "New collection")
      .getByRole("button", { name: "Create collection" })
      .click();
    await expect(
      page.getByRole("heading", { name: "Shared Mix" }),
    ).toBeVisible();

    // The other browser was never touched, yet it now lists the collection.
    await expect(
      watcher.getByRole("button", { name: "Play all Shared Mix", exact: true }),
    ).toBeVisible({ timeout: 10_000 });
    expect((await collections(request)).map((c) => c.name)).toContain(
      "Shared Mix",
    );
  } finally {
    await observer.close();
  }
});

test("the library tools fit a phone screen", async ({ page }) => {
  await page.goto("/");
  await signIn(page);
  await page.setViewportSize({ width: 390, height: 844 });
  await page
    .getByRole("navigation", { name: "Mobile navigation" })
    .getByRole("button", { name: "Library" })
    .click();
  for (const name of ["Upload MIDI", "New collection"]) {
    const button = page.getByRole("button", { name, exact: true });
    await expect(button).toBeVisible();
    const box = (await button.boundingBox())!;
    expect(box.height).toBeGreaterThanOrEqual(44);
    expect(box.x + box.width).toBeLessThanOrEqual(390);
  }
  await page.getByRole("button", { name: "Upload MIDI" }).click();
  const upload = panel(page, "Add MIDI files");
  await upload
    .locator('input[type="file"]')
    .setInputFiles([
      midi(
        "A very long file name that keeps going and going and going for the phone screen.mid",
        80,
      ),
    ]);
  await expect(
    upload.getByRole("button", { name: "Add 1 file" }),
  ).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(
    390,
  );
  for (const control of [
    upload.getByLabel("Add to"),
    upload.getByRole("button", { name: "Add 1 file" }),
  ]) {
    const box = (await control.boundingBox())!;
    expect(box.x).toBeGreaterThanOrEqual(0);
    expect(box.x + box.width).toBeLessThanOrEqual(390);
  }
});
