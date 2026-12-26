const byId = (id) => document.getElementById(id);
const EVERYWHERE = { origins: ["http://*/*", "https://*/*"] };

document.documentElement.lang = chrome.i18n.getUILanguage();
for (const e of document.querySelectorAll("[data-text]")) e.textContent = chrome.i18n.getMessage(e.dataset.text);

(async () => {
  const [now, [tab]] = await Promise.all([settings(), chrome.tabs.query({ active: true, currentWindow: true })]);
  const site = siteOf(tab?.url);

  byId("on").checked = now.on;
  byId("on").onchange = (e) => chrome.storage.local.set({ on: e.target.checked });

  byId("site").title = site;
  byId("notHere").disabled = !site;
  byId("notHere").checked = isOn(now.leave, tab?.url);
  byId("notHere").onchange = async (e) => {
    // off also takes out example.org when this is files.example.org, or it would still be on
    const others = (await settings()).leave.filter((s) => !isOn([s], tab.url));
    chrome.storage.local.set({ leave: e.target.checked ? [...others, site] : others });
  };

  byId("smallest").value = now.smallest.toLocaleString(undefined, { useGrouping: false });
  byId("smallest").oninput = (e) => {
    const size = Number(e.target.value.replace(",", ".") || 0);
    e.target.setAttribute("aria-invalid", !(size >= 0));
    if (size >= 0) chrome.storage.local.set({ smallest: size });
  };

  // only shown when something is missing
  byId("away").title = chrome.i18n.getMessage("awayTip");
  tell({ hello: true }).then((a) => (byId("away").hidden = a?.ok === true), () => (byId("away").hidden = false));
  byId("access").hidden = await chrome.permissions.contains(EVERYWHERE);
  byId("access").onclick = () => {
    chrome.permissions.request(EVERYWHERE);
    window.close();
  };
})();
