const BROWSERS = ["Safari Technology Preview", "Safari"];
const FIND = `
  const videos = [];
  const walk = (page) => {
    videos.push(...page.querySelectorAll("video"));
    for (const frame of page.querySelectorAll("iframe")) {
      try { if (frame.contentDocument) walk(frame.contentDocument); } catch (error) {}
    }
  };
  walk(document);
  const score = (v) => (v.paused ? 0 : v.muted ? 1e8 : 2e8) + v.clientWidth * v.clientHeight;
  const video = videos.filter((v) => v.readyState > 0).sort((a, b) => score(b) - score(a))[0];
`;

function browser() {
  const name = BROWSERS.find((candidate) => Application(candidate).running());
  return name ? Application(name) : null;
}

function findTab(app, id) {
  return app.windows.byId(id.window).tabs[id.index - 1];
}
