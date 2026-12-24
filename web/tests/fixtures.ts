import { expect, type Page } from "@playwright/test";

export const controlHeaders = { "x-disklavier-control": "1" };

/** A tiny valid MIDI file: `pairs` notes of a quarter note each. Another `note` makes another file. */
export function smf(note: number, pairs = 1): Buffer {
  const notes = Buffer.from([0, 0x90, note, 90, 0x60, 0x80, note, 0]);
  const track = Buffer.concat([
    ...Array.from({ length: pairs }, () => notes),
    Buffer.from([0, 0xff, 0x2f, 0]),
  ]);
  const size = Buffer.alloc(4);
  size.writeUInt32BE(track.length);
  return Buffer.concat([
    Buffer.from([0x4d, 0x54, 0x68, 0x64, 0, 0, 0, 6, 0, 0, 0, 1, 0, 0x60]),
    Buffer.from("MTrk"),
    size,
    track,
  ]);
}

export async function signIn(page: Page, password: string) {
  await page
    .getByRole("navigation", { name: "Session" })
    .getByRole("button", { name: "Settings" })
    .click();
  await page.getByLabel("Player password").fill(password);
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  await expect(page.getByRole("button", { name: "Sign out" })).toBeVisible();
}
