// Browser acceptance for the panel's CRL-failure surface, against the published contract.
//
// The payloads come from scripts/panel-qa/fixtures/crl-refused.json, which the Rust test
// `agent::tests::the_panel_crl_fixture_is_what_the_agent_publishes_for_a_refused_bundle` regenerates
// from a real pair CA whose ca.crl is concatenated with itself. This script also reads
// contracts/crl_failure_surface.json and holds the panel to it: every published severity must render
// with the visual the contract maps it to, and the cause and remedy on screen must be the agent's
// values, not a re-derivation. It proves what a browser renders for that agent payload; it does not
// run the carriers.
// Run: NODE_PATH=/path/to/node_modules node scripts/panel-qa/crl-refused.js
const { chromium } = require('playwright');
const http = require('http');
const fs = require('fs');
const path = require('path');
const vm = require('vm');

const ROOT = path.resolve(__dirname, '../..');
const PANEL = path.join(ROOT, 'panel');
const FIXTURE = JSON.parse(fs.readFileSync(path.join(__dirname, 'fixtures', 'crl-refused.json'), 'utf8'));
const CONTRACT = JSON.parse(fs.readFileSync(path.join(ROOT, 'contracts', 'crl_failure_surface.json'), 'utf8'));
// The panel's severity map and pill labels are generated from the contract, not written in the panel.
// Load the same files the page loads, so a hand-edited or stale generated module fails here by name.
const loadScript = (file, name) => {
  const sandbox = { window: {} };
  vm.runInNewContext(fs.readFileSync(file, 'utf8'), sandbox, { filename: name });
  return sandbox.window;
};
const PANEL_CONTRACT = loadScript(path.join(PANEL, 'crl-contract.js'), 'panel/crl-contract.js').BAFT_CRL_CONTRACT;
const DICT = loadScript(path.join(PANEL, 'i18n.js'), 'panel/i18n.js').BAFT_I18N;
const results = [];
const ok = (name, pass, detail = '') => results.push({ name, pass: !!pass, detail });
const mime = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css' };
const remedyText = id => {
  const remedy = CONTRACT.remedies.find(r => r.id === id);
  return remedy ? remedy.text : '<contract has no remedy ' + id + '>';
};

function serve() {
  return http.createServer((req, res) => {
    const urlPath = decodeURIComponent(new URL(req.url, 'http://127.0.0.1').pathname);
    const name = urlPath === '/' ? 'index.html' : urlPath.replace(/^\//, '');
    const file = path.resolve(PANEL, name);
    if (!file.startsWith(PANEL + path.sep) && file !== path.join(PANEL, 'index.html')) {
      res.writeHead(403).end(); return;
    }
    fs.readFile(file, (err, bytes) => {
      if (err) { res.writeHead(404).end(); return; }
      res.writeHead(200, { 'Content-Type': mime[path.extname(file)] || 'application/octet-stream' });
      res.end(bytes);
    });
  });
}

/* The status and security documents the agent serves, minus the fields this check does not touch.
   `scenario` is 'readable' or 'refused'; only the CRL values differ, and they are the fixture's.
   `severity` overrides the refused warning's severity, to drive every contract severity through the
   real renderer. */
function documents(scenario, severity) {
  const now = Math.floor(Date.now() / 1000);
  const crl = FIXTURE[scenario];
  const warning = scenario === 'refused'
    ? [Object.assign({}, crl.warning, severity ? { severity } : {})]
    : [];
  return {
    status: {
      version: '0.5.0', engine: 'tcp-tls', instance: 'node1', listener_accepting: true,
      config: { configuration: {
        tunnel_id: 'tunnel-1', local_identity: 'node1', peer_identity: 'node2', direction: 'forward',
        mode: 'service', peer_certificate_pin_configured: true, ca_file_present: true,
        certificate_file_present: true, private_key_source: '/etc/baft-tunnel/private.key'
      } },
      tunnel: { state: 'session_authorized', last_verified_unix: now - 5, last_failure: null, tiers: {
        unit: { result: 'active' }, listener: { result: 'pass' },
        authorized_session: { result: 'observed', peer_id: 'node2' },
        data_path: { result: 'unknown' }, integrity: { result: 'unknown' } } },
      warnings: warning
    },
    security: {
      engine: 'tcp-tls', tls: true,
      crl_state: crl.crl_state,
      crl_seconds_remaining: scenario === 'refused' ? null : 864000,
      crl_error: crl.crl_error,
      crl_next: crl.crl_next,
      certificate_seconds_remaining: 8640000,
      certificate_state: 'ok'
    }
  };
}

(async () => {
  // The fixture and the contract describe the same refusal. If the agent's payload and the published
  // contract disagree, the panel cannot be expected to satisfy both, so fail here by name.
  ok('contract: the duplicate-issuer cause has its own remedy',
    remedyText('duplicate-issuer-bundle').includes('one list per issuer'));
  ok('fixture: the agent crl_next is the contract remedy for this cause',
    FIXTURE.refused.crl_next === remedyText('duplicate-issuer-bundle'), FIXTURE.refused.crl_next);
  ok('fixture: the refused warning severity is the contract severity for unknown',
    FIXTURE.refused.warning.severity === CONTRACT.warning.severity_by_state.unknown);
  ok('fixture: crl_error is one line and names the file',
    FIXTURE.refused.crl_error.split('\n').length === 1 && /ca\.crl/.test(FIXTURE.refused.crl_error));

  // The panel carries no mapping of its own: the module it loads at runtime is the contract's.
  ok('panel: the generated module carries the contract severity map',
    JSON.stringify(PANEL_CONTRACT && PANEL_CONTRACT.severityMap) === JSON.stringify(CONTRACT.panel.severity_map),
    JSON.stringify(PANEL_CONTRACT && PANEL_CONTRACT.severityMap));
  ok('panel: the generated module carries the contract label keys',
    JSON.stringify(PANEL_CONTRACT && PANEL_CONTRACT.severityLabels) === JSON.stringify(CONTRACT.panel.severity_labels),
    JSON.stringify(PANEL_CONTRACT && PANEL_CONTRACT.severityLabels));
  ok('panel: the generated module lists exactly the contract severities',
    JSON.stringify(PANEL_CONTRACT && PANEL_CONTRACT.severities) === JSON.stringify(CONTRACT.warning.severity_values));
  ok('panel: the generated module names the source of truth',
    !!PANEL_CONTRACT && PANEL_CONTRACT.source === 'contracts/crl_failure_surface.json',
    PANEL_CONTRACT && PANEL_CONTRACT.source);

  const server = serve();
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const base = 'http://127.0.0.1:' + server.address().port;
  // --no-sandbox/--disable-dev-shm-usage: unprivileged CI and container hosts have no user namespaces
  // and a small /dev/shm, which crash Chromium before the page loads.
  const browser = await chromium.launch({
    headless: true,
    executablePath: process.env.CHROME_BIN || undefined,
    args: ['--no-sandbox', '--disable-dev-shm-usage', '--disable-gpu']
  });
  try {
    for (const lang of ['en', 'fa']) {
      const cases = ['readable', 'refused']
        .concat(CONTRACT.warning.severity_values.map(severity => 'severity:' + severity));
      for (const scenario of cases) {
        const severityCase = scenario.startsWith('severity:');
        const severity = severityCase ? scenario.slice('severity:'.length) : null;
        const kind = severityCase ? 'refused' : scenario;
        const docs = documents(kind, severity);
        const context = await browser.newContext({ viewport: { width: 1280, height: 900 } });
        const page = await context.newPage();
        page.setDefaultTimeout(7000);
        const pageErrors = [];
        page.on('pageerror', e => pageErrors.push(String(e)));
        await page.addInitScript(([token, locale]) => {
          sessionStorage.setItem('token', token);
          sessionStorage.setItem('lang', locale);
        }, ['test-token', lang]);
        await page.route('**/v1/**', route => {
          const url = new URL(route.request().url());
          const json = (body, status = 200) => route.fulfill({ status, json: body });
          if (url.pathname === '/v1/status') return json(docs.status);
          if (url.pathname === '/v1/security') return json(docs.security);
          if (url.pathname === '/v1/history') return json({ samples: [], interval_s: 5, capacity: 100, alerts: [] });
          if (url.pathname === '/v1/traffic') return json({ available: false });
          if (url.pathname === '/v1/audit') return json({ entries: [] });
          if (url.pathname === '/v1/engines') return json({ engines: [] });
          if (url.pathname === '/v1/desired') return json({ revision: 1, desired: null });
          if (url.pathname === '/v1/host/tunnels') return json({ tunnels: [] });
          return json({ error: 'unexpected test API route' }, 404);
        });
        const tag = lang + '/' + scenario;
        const mainText = () => page.locator('#main').innerText();

        // Overview: the warnings card is where an operator first sees a refused CRL.
        await page.goto(base + '/#/');
        await page.waitForSelector('.shell');
        await page.waitForSelector('#main .warns, #main .card');
        await page.waitForTimeout(150);
        // What the browser actually loaded: the generated module, not a table in ui.js.
        const loaded = await page.evaluate(() => window.BAFT_CRL_CONTRACT || null);
        ok(tag + ' the page loaded the generated contract module',
          !!loaded && JSON.stringify(loaded.severityMap) === JSON.stringify(CONTRACT.panel.severity_map)
            && JSON.stringify(loaded.severityLabels) === JSON.stringify(CONTRACT.panel.severity_labels),
          JSON.stringify(loaded && loaded.severityMap));
        const overview = await mainText();
        if (severityCase) {
          // The contract fixes the visual for every severity the agent may emit.
          const visual = CONTRACT.panel.severity_map[severity];
          ok(tag + ' the panel maps the published severity to the contract visual',
            !!visual && (await page.locator('#main li.w-' + visual).count()) >= 1,
            'expected li.w-' + visual);
          // The pill must carry a translated label, not the raw i18n key.
          const pill = await page.locator('#main li.w-' + visual + ' .badge.' + visual).first().innerText().catch(() => '');
          ok(tag + ' the mapped severity carries a translated label',
            pill.trim().length > 0 && !/^sev\./.test(pill.trim()), pill);
          // And that label is the contract's key, translated — not a string the panel chose.
          // The badge is the glyph plus the label (the glyph is aria-hidden, so the word is the text).
          const expectedLabel = DICT[lang] && DICT[lang][CONTRACT.panel.severity_labels[visual]];
          const word = pill.trim().split(/\s+/).pop();
          ok(tag + ' the pill text is the contract label for this severity',
            !!expectedLabel && word === expectedLabel,
            'expected "' + expectedLabel + '" got "' + pill.trim() + '"');
          ok(tag + ' the agent warning text is still shown for this severity',
            overview.includes(FIXTURE.refused.warning.text));
        } else if (kind === 'refused') {
          ok(tag + ' overview prints the agent warning text', overview.includes(FIXTURE.refused.warning.text), overview.slice(0, 300));
          ok(tag + ' overview prints the agent next action', overview.includes(FIXTURE.refused.warning.next), overview.slice(0, 300));
          ok(tag + ' overview renders the error severity as an error, not sev.undefined',
            !/sev\.undefined/.test(overview) && (await page.locator('#main li.w-bad').count()) >= 1);
          ok(tag + ' overview does not fall back to the old CRL lifetime wording',
            !/The CRL expires in less than 7 days|CRL کمتر از ۷ روز/.test(overview));
          const badge = await page.locator('.count').first().innerText().catch(() => '');
          // The badge is localized (۱ in Persian), so accept either numeral rather than a locale guess.
          ok(tag + ' notifies the operator (badge is not silent)', /^[1۱]$/.test(badge.trim()), badge);
        } else {
          ok(tag + ' a loadable CRL raises no CRL warning',
            !overview.includes('two CRLs from the same issuer') && (await page.locator('#main li.w-bad').count()) === 0,
            overview.slice(0, 300));
        }

        // Servers: the CRL row carries the same cause and the same remedy as the endpoint.
        if (!severityCase) {
          await page.goto(base + '/#/servers');
          await page.waitForSelector('.shell');
          await page.waitForTimeout(250);
          if (kind === 'refused') {
            const reason = page.locator('[data-crl-reason]');
            const next = page.locator('[data-crl-next]');
            ok(tag + ' servers renders the agent crl_error', (await reason.count()) === 1, String(await reason.count()));
            if (await reason.count()) {
              const shown = (await reason.innerText()).trim();
              ok(tag + ' rendered cause equals the agent crl_error', shown === FIXTURE.refused.crl_error, shown);
            }
            ok(tag + ' servers renders the agent crl_next', (await next.count()) === 1);
            if (await next.count()) {
              const shown = (await next.innerText()).trim();
              ok(tag + ' rendered remedy equals the agent crl_next', shown === FIXTURE.refused.crl_next, shown);
              ok(tag + ' rendered remedy equals the published contract remedy',
                shown === remedyText('duplicate-issuer-bundle'), shown);
            }
            const row = (await page.locator('dd:has([data-crl-reason])').innerText().catch(() => '')) || '';
            ok(tag + ' the CRL row no longer reads as a merely missing file',
              row.length > 0 && row.trim() !== '—' && !/^—$/.test(row.trim()), row);
            // The panel shows the agent's one remedy; the endpoint and the warning must not differ.
            ok(tag + ' the endpoint and the status warning carry the same remedy',
              FIXTURE.refused.warning.next === FIXTURE.refused.crl_next);
          } else {
            ok(tag + ' servers shows a lifetime instead of a cause',
              (await page.locator('[data-crl-reason]').count()) === 0);
            const row = (await page.locator('dd').filter({ hasText: /days|روز/ }).first().innerText().catch(() => '')) || '';
            ok(tag + ' servers still shows the readable CRL lifetime', /days|روز/.test(row), row);
          }
        }
        ok(tag + ' has no browser errors', pageErrors.length === 0, pageErrors.join('; '));
        await context.close();
      }
    }
  } finally {
    await browser.close();
    server.close();
  }
  for (const r of results) console.log((r.pass ? 'PASS' : 'FAIL') + ' | ' + r.name + (r.detail ? ' | ' + r.detail : ''));
  process.exitCode = results.some(r => !r.pass) ? 1 : 0;
})();
