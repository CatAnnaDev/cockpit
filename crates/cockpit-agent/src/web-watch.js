ObjC.import("Foundation");
const output = $.NSFileHandle.fileHandleWithStandardOutput;
const PROBE = `(() => { ${FIND}
  if (!video) return "";
  return JSON.stringify({
    playing: !video.paused,
    elapsed: video.currentTime || 0,
    duration: Number.isFinite(video.duration) ? video.duration : 0,
    volume: video.volume,
    muted: video.muted,
    speed: video.playbackRate,
  });
})()`;
const FULL_SCAN = 5;
let round = 0;
let followed = null;

function emit(message) {
  output.writeData($(JSON.stringify(message) + "\n").dataUsingEncoding(4));
}

function site(url) {
  const match = /^https?:\/\/(?:www\.)?([^\/:?#]+)/.exec(url || "");
  return match ? match[1] : "";
}

function listTabs(app) {
  const tabs = [];
  for (const window of app.windows()) {
    let names, addresses, current;
    try {
      names = window.tabs.name();
      addresses = window.tabs.url();
      current = window.currentTab.index();
    } catch (error) {
      continue;
    }
    const id = window.id();
    names.forEach((title, position) => tabs.push({
      id: { window: id, index: position + 1 },
      title: title || "",
      site: site(addresses[position]),
      active: position + 1 === current,
    }));
  }
  return tabs;
}

function same(a, b) {
  return a !== null && b !== null && a.window === b.window && a.index === b.index;
}

function probe(app, tab) {
  const reply = app.doJavaScript(PROBE, { in: findTab(app, tab.id) });
  return reply ? { tab: tab.id, title: tab.title, site: tab.site, ...JSON.parse(reply) } : null;
}

function findVideo(app, tabs) {
  const everything = round++ % FULL_SCAN === 0;
  const candidates = tabs.filter((tab) => everything || tab.active || same(tab.id, followed));
  const found = [];
  let refusal = null;
  for (const tab of candidates) {
    try {
      const video = probe(app, tab);
      if (video) found.push({ video, active: tab.active });
    } catch (error) {
      if (/Allow JavaScript from Apple Events/.test(String(error))) {
        refusal = error;
        break;
      }
    }
  }
  if (refusal) return { access: "unscripted", video: null };
  const rank = ({ video, active }) =>
    (video.playing ? 4 : 0) + (same(video.tab, followed) ? 2 : 0) + (active ? 1 : 0);
  found.sort((a, b) => rank(b) - rank(a));
  const video = found.length ? found[0].video : null;
  followed = video ? video.tab : null;
  return { access: "full", video };
}

while (true) {
  let message = { access: "closed", tabs: [], video: null };
  try {
    const app = browser();
    if (app) {
      const tabs = listTabs(app);
      message = { tabs, ...findVideo(app, tabs) };
    }
  } catch (error) {
    if (error.errorNumber === -1743) message.access = "denied";
  }
  emit(message);
  $.NSThread.sleepForTimeInterval(0.8);
}
