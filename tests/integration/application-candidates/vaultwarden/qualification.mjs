// SPDX-License-Identifier: AGPL-3.0-only
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { readFile, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";

const phase = process.argv[2];
const statePath = process.env.VAULTWARDEN_FIXTURE_STATE;
assert.ok(["seed", "recover", "verify"].includes(phase) && statePath,
  "Usage: VAULTWARDEN_FIXTURE_STATE=<private path> node qualification.mjs seed|recover|verify");
const { chromium } = createRequire(process.env.VAULTWARDEN_PLAYWRIGHT_PACKAGE ?? import.meta.url)("playwright-core");

function loopbackOrigin(name, protocol) {
  const url = new URL(process.env[name]);
  assert.ok(url.protocol === protocol && url.hostname === "localhost" && url.port && url.href === url.origin + "/",
    `${name} must be a dedicated ${protocol} loopback origin forwarded from a disposable guest`);
  return url.origin;
}

const vault = loopbackOrigin("VAULTWARDEN_ORIGIN", "https:");
const mailpit = loopbackOrigin("VAULTWARDEN_MAILPIT_ORIGIN", "http:");
const itemName = "Vaultwarden qualification item";
const attachmentName = "qualification.bin";
const owner = "vault-owner@example.test";
const contact = "vault-trustee@example.test";
const pin = process.env.VAULTWARDEN_TLS_SPKI;
assert.match(pin ?? "", /^[A-Za-z0-9+/]{43}=$/, "Expected a SHA-256 SPKI pin for the ephemeral TLS certificate");
const browser = await chromium.launch({
  executablePath: process.env.VAULTWARDEN_BROWSER,
  args: [`--ignore-certificate-errors-spki-list=${pin}`],
});
let step = "starting the browser";

async function newPage() {
  const context = await browser.newContext({ locale: "en-US" });
  await context.route("**/*", route => new URL(route.request().url()).origin === vault
    ? route.continue()
    : route.abort());
  const page = await context.newPage();
  page.setDefaultTimeout(15000);
  return page;
}

async function logIn(page, email, password, accepted = true) {
  await page.goto(vault + "/#/login");
  await page.getByLabel(/Email address/).fill(email);
  await page.getByRole("button", { name: "Continue", exact: true }).click();
  await page.getByRole("textbox", { name: "Master password * (required)", exact: true }).fill(password);
  const tokenReply = page.waitForResponse(response => new URL(response.url()).pathname === "/identity/connect/token");
  await page.getByRole("button", { name: "Log in", exact: true }).click();
  const status = (await tokenReply).status();
  assert.equal(status, accepted ? 200 : 400);
  if (accepted) {
    const later = page.getByRole("button", { name: "Add it later", exact: true });
    await later.or(page.locator("vault-new-cipher-menu button")).first().waitFor();
    if (await later.isVisible()) {
      await later.click();
      await page.getByRole("link", { name: /Skip to web app/i }).click();
    }
    await page.waitForFunction(() => document.title === "Vaults | Vaultwarden Web");
    const skipTour = page.getByRole("button", { name: "Skip", exact: true });
    await skipTour.or(page.getByRole("button", { name: "Add", exact: true })).first().waitFor();
    if (await skipTour.isVisible()) await skipTour.click();
  }
}

async function waitForMail(email, subject) {
  for (let attempt = 0; attempt < 30; attempt++) {
    const response = await fetch(mailpit + "/api/v1/messages");
    assert.ok(response.ok, "Mailpit message listing failed");
    const { messages } = await response.json();
    const message = messages.find(message => message.Subject === subject &&
      message.To.some(recipient => recipient.Address === email));
    if (message) {
      const response = await fetch(mailpit + "/api/v1/message/" + encodeURIComponent(message.ID));
      assert.ok(response.ok, "Mailpit message read failed");
      return response.json();
    }
    await new Promise(resolve => setTimeout(resolve, 500));
  }
  throw new Error("Expected test message did not reach Mailpit");
}

async function mailLink(page, email, subject, id) {
  const { HTML } = await waitForMail(email, subject);
  const href = await page.evaluate(({ html, id }) =>
    new DOMParser().parseFromString(html, "text/html").querySelector(`a[data-testid="${id}"]`)?.getAttribute("href"),
  { html: HTML, id });
  assert.ok(href, "Expected link missing in test message");
  const url = new URL(href);
  assert.equal(url.origin, vault, "Invitation link must target the disposable vault");
  return url.href;
}

async function createInvitedAccount(admin, email, password) {
  step = `inviting ${email} from the isolated operator console`;
  await admin.getByRole("textbox", { name: "Enter email" }).fill(email);
  await admin.getByRole("button", { name: "Invite", exact: true }).click();
  await admin.getByRole("row").filter({ hasText: email }).getByText("Invited", { exact: true }).waitFor();
  const page = await newPage();
  await page.goto(vault);
  step = `opening the captured registration invitation for ${email}`;
  await page.goto(await mailLink(page, email, "Join Qualification", "invite"));
  step = `submitting the web vault registration for ${email}`;
  await page.getByRole("textbox", { name: "Master password * (required)", exact: true }).fill(password);
  await page.getByRole("textbox", { name: /Confirm master password/ }).fill(password);
  await page.getByRole("checkbox", { name: "Check known data breaches for this password" }).uncheck();
  const registered = page.waitForResponse(response => new URL(response.url()).pathname.endsWith("/accounts/register/finish"));
  await page.getByRole("button", { name: "Create account", exact: true }).click();
  assert.equal((await registered).status(), 200);
  await page.context().close();
  const session = await newPage();
  step = `opening the new encrypted vault for ${email}`;
  await logIn(session, email, password);
  return session;
}

async function emergencyAccess(page, email) {
  await page.getByRole("button", { name: email }).click();
  await page.getByRole("menuitem", { name: "Account settings" }).click();
  await page.getByRole("link", { name: "Emergency access" }).click();
}

async function manageContact(page, action) {
  await page.getByRole("button", { name: "Options" }).click();
  await page.getByRole("menuitem", { name: action, exact: true }).click();
}

async function expectNotice(page, message) {
  await page.getByText(message, { exact: true }).waitFor();
}

async function createItem(page, state) {
  await page.getByRole("button", { name: "Add", exact: true }).click();
  await page.getByRole("menuitem", { name: "Note", exact: true }).click();
  await page.getByRole("textbox", { name: /Item name/ }).fill(itemName);
  await page.getByRole("textbox", { name: /Notes/ }).fill(state.note);
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await page.getByRole("dialog", { name: "View note" }).waitFor();
  await page.keyboard.press("Escape");
  await page.getByRole("row").filter({ hasText: itemName }).getByRole("button", { name: "More options" }).click();
  await page.getByRole("menuitem", { name: "Attachments", exact: true }).click();
  await page.locator('input[type="file"]').setInputFiles({
    name: attachmentName, mimeType: "application/octet-stream", buffer: Buffer.from(state.attachment, "base64")
  });
  const uploaded = page.waitForResponse(response => response.request().method() === "POST" &&
    /\/api\/ciphers\/[^/]+\/attachment\/(?!v2$)[^/]+$/.test(new URL(response.url()).pathname));
  await page.getByRole("button", { name: "Upload", exact: true }).click();
  assert.ok((await uploaded).ok(), "Attachment upload must complete on the server");
}

async function verifyItem(page, state) {
  await page.getByRole("button", { name: itemName, exact: true }).click();
  await page.getByText(state.note, { exact: true }).waitFor();
  const dialog = page.getByRole("dialog");
  const downloaded = page.waitForEvent("download");
  await dialog.getByRole("button", { name: /Download/ }).click();
  const download = await downloaded;
  assert.equal(download.suggestedFilename(), attachmentName, "Decrypted attachment filename");
  assert.ok((await readFile(await download.path())).equals(Buffer.from(state.attachment, "base64")),
    "Decrypted attachment bytes differ");
  await download.delete();
  await dialog.getByRole("button", { name: "Close", exact: true }).click();
}

try {
  if (phase === "seed") {
    const state = {
      ownerPassword: randomBytes(24).toString("base64url"),
      contactPassword: randomBytes(24).toString("base64url"),
      replacement: randomBytes(24).toString("base64url"),
      note: randomBytes(24).toString("hex"),
      attachment: randomBytes(1024).toString("base64"),
    };
    const admin = await newPage();
    step = "opening the isolated operator console";
    await admin.goto(vault + "/admin");
    const adminToken = (await readFile(process.env.VAULTWARDEN_ADMIN_TOKEN_FILE, "utf8")).trim();
    await admin.getByRole("textbox", { name: "Enter admin token" }).fill(adminToken);
    await admin.getByRole("button", { name: "Enter", exact: true }).click();
    await admin.getByRole("link", { name: "Users", exact: true }).click();
    step = "registering the first owner after the operator invitation";
    const ownerPage = await createInvitedAccount(admin, owner, state.ownerPassword);
    step = "registering the independent recovery contact";
    const contactPage = await createInvitedAccount(admin, contact, state.contactPassword);
    await admin.context().close();
    step = "creating the encrypted item and uploading the attachment";
    await createItem(ownerPage, state);
    step = "verifying the original item and attachment in a fresh session";
    await ownerPage.context().close();
    let ownerSession = await newPage();
    await logIn(ownerSession, owner, state.ownerPassword);
    await verifyItem(ownerSession, state);
    step = "enrolling the trusted contact for takeover";
    await emergencyAccess(ownerSession, owner);
    await ownerSession.getByRole("button", { name: "Add emergency contact" }).click();
    const invitation = ownerSession.getByRole("dialog", { name: "Invite emergency contact" });
    await invitation.getByRole("textbox", { name: /Email.*required/ }).fill(contact);
    await invitation.getByRole("radio", { name: /Takeover Can reset your/ }).check();
    await invitation.getByRole("button", { name: "Save", exact: true }).click();
    step = "accepting the trusted contact invitation from the isolated mailbox";
    await contactPage.goto(await mailLink(contactPage, contact, "Emergency access for " + owner, "emergency"));
    await expectNotice(contactPage, "Invitation accepted");
    step = "confirming the trusted contact";
    await ownerSession.context().close();
    ownerSession = await newPage();
    await logIn(ownerSession, owner, state.ownerPassword);
    await emergencyAccess(ownerSession, owner);
    await ownerSession.getByText("Needs confirmation", { exact: true }).waitFor();
    await manageContact(ownerSession, "Confirm");
    await ownerSession.getByRole("button", { name: "Confirm", exact: true }).click();
    await waitForMail(contact, "Emergency access contact for " + owner + " confirmed");
    step = "requesting and approving recovery using the owner’s existing session";
    await emergencyAccess(contactPage, contact);
    await manageContact(contactPage, "Request Access");
    await contactPage.getByRole("button", { name: "Request Access", exact: true }).click();
    await waitForMail(owner, "Emergency access request by " + contact + " initiated");
    await ownerSession.context().close();
    ownerSession = await newPage();
    await logIn(ownerSession, owner, state.ownerPassword);
    await emergencyAccess(ownerSession, owner);
    await manageContact(ownerSession, "Approve");
    await ownerSession.getByRole("button", { name: "Approve", exact: true }).click();
    await waitForMail(contact, "Emergency access request for " + owner + " approved");
    await writeFile(statePath, JSON.stringify(state), { flag: "wx", mode: 0o600 });
    console.log("Created and read the private vault item and attachment; enrolled and approved the recovery contact.");
  } else {
    const state = JSON.parse(await readFile(statePath, "utf8"));
    if (phase === "recover") {
      step = "taking over the restored vault from a fresh trusted contact session";
      const contactPage = await newPage();
      await logIn(contactPage, contact, state.contactPassword);
      await emergencyAccess(contactPage, contact);
      await manageContact(contactPage, "Takeover");
      await contactPage.getByRole("textbox", { name: "New master password * (required)", exact: true }).fill(state.replacement);
      await contactPage.getByRole("textbox", { name: /Confirm new master password/ }).fill(state.replacement);
      const reset = contactPage.waitForResponse(response => response.request().method() === "POST" &&
        /\/api\/emergency-access\/[^/]+\/password$/.test(new URL(response.url()).pathname));
      await contactPage.getByRole("button", { name: "Save", exact: true }).click();
      assert.ok((await reset).ok(), "Trusted contact must complete emergency takeover");
      await contactPage.context().close();
      step = "checking that the old password is rejected with a fresh browser session";
      const rejected = await newPage();
      await logIn(rejected, owner, state.ownerPassword, false);
      await rejected.context().close();
    }
    step = "reading and downloading through a fresh session using the replacement password";
    const ownerPage = await newPage();
    await logIn(ownerPage, owner, state.replacement);
    await verifyItem(ownerPage, state);
    console.log("Replacement password opens the vault; the decrypted note, attachment filename and bytes match.");
  }
} catch (error) {
  // Playwright traces, action logs, message bodies and state may contain fixture credentials.
  console.error(`Vaultwarden qualification failed while ${step} (${error.name}).`);
  process.exitCode = 1;
} finally {
  await browser.close();
}
