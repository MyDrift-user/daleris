// What the background and the popup share.

/** What Daleris is registered as with the browser, see src/browser.rs. */
const HOST = "io.github.mydrift_user.daleris";

const settings = () => chrome.storage.local.get({
  on: true,
  // in megabytes; smaller files stay with the browser
  smallest: 0,
  // the sites whose downloads stay with the browser
  leave: [],
});

/** Starts Daleris for one message and gives back its answer. Fails when it isn't there. */
const tell = (message) => chrome.runtime.sendNativeMessage(HOST, message);

const isWeb = (url) => /^https?:\/\//i.test(url || "");

const siteOf = (url) => (isWeb(url) ? new URL(url).hostname.replace(/^www\./, "") : "");

/** Is this address on one of the sites, or on a part of it such as files.example.org? */
const isOn = (sites, url) => {
  const host = siteOf(url);
  return sites.some((s) => s && (host === s || host.endsWith("." + s)));
};
