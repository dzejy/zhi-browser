"""Verify both local promotion entries in a real browser using a disposable context."""
import json
from pathlib import Path
from playwright.sync_api import sync_playwright


def wait_for_visible_title(page, selector):
    page.wait_for_function("""selector => {
        const title = document.querySelector(selector).getBoundingClientRect();
        const header = document.querySelector('#navbar').getBoundingClientRect();
        return title.top >= header.bottom && title.bottom <= innerHeight;
    }""", arg=selector, timeout=12000)


root = Path(__file__).resolve().parents[1]
out = root / 'tmp-qa-ui' / 'audit-promo'
navigation = out / 'navigation'
navigation.mkdir(parents=True, exist_ok=True)
checks = []
with sync_playwright() as playwright:
    browser = playwright.chromium.launch(channel='msedge')
    for folder, source in [('root', root / 'index.html'), ('zhi-web', root / 'zhi-web' / 'index.html')]:
        for width, height in [(1920, 1080), (1600, 900), (1440, 900), (1366, 768), (390, 844)]:
            context = browser.new_context(viewport={'width': width, 'height': height}, reduced_motion='reduce')
            page = context.new_page()
            failed_resources, errors = [], []
            page.route('http**/*', lambda route: route.abort('internetdisconnected'))
            page.on('pageerror', lambda error: errors.append(str(error)))
            page.on('requestfailed', lambda req: failed_resources.append(req.url))
            page.goto(source.as_uri(), wait_until='load')
            page.evaluate('document.fonts.ready')
            hero = page.locator('h1')
            link = page.locator('.hero .btn-secondary, a.btn-secondary[href="#region-ai"]').first
            hero_text = ''.join(hero.inner_text().split())
            metrics = page.evaluate("""() => ({
                fits:document.documentElement.scrollWidth <= innerWidth + 1,
                logo:!!document.querySelector('.logo-icon img')?.naturalWidth,
                targets:[...document.querySelectorAll('a[href^="#"]')].every(a=>a.hash.length<2||!!document.getElementById(a.hash.slice(1)))
            })""")
            page.screenshot(path=str(out / f'{folder}-{width}.png'), animations='disabled')
            link.focus()
            link.press('Enter')
            wait_for_visible_title(page, '#region-ai .section-title')
            landed = page.evaluate("location.hash === '#region-ai'")
            next_section = page.locator('.nav-links a[href="#region-tools"]')
            next_section.focus()
            next_section.press('Enter')
            wait_for_visible_title(page, '#region-tools .section-title')
            assert page.evaluate("location.hash === '#region-tools'")
            if width == 390:
                assert page.locator('.nav-links').evaluate('el => el.scrollWidth > el.clientWidth')
                last_link = page.locator('.nav-links a[href="#roadmap"]')
                last_link.focus()
                assert page.locator('.nav-links').evaluate('el => el.scrollLeft > 0')
                last_link.press('Enter')
                wait_for_visible_title(page, '#roadmap .section-title')
                page.go_back()
                wait_for_visible_title(page, '#region-tools .section-title')
            page.go_back()
            wait_for_visible_title(page, '#region-ai .section-title')
            if width >= 1600:
                page.locator('#toc a[href="#passwords"]').click()
                wait_for_visible_title(page, '#passwords h2')
                assert page.evaluate("location.hash === '#passwords'")

            page.goto('about:blank')
            page.goto(source.as_uri() + '#screenshot')
            page.evaluate('document.fonts.ready')
            wait_for_visible_title(page, '#screenshot h2')
            layout = page.evaluate("""() => {
                const rect = selector => document.querySelector(selector).getBoundingClientRect();
                const range = new Range();
                range.selectNodeContents(document.querySelector('.nav-cta'));
                const left = rect('#toc'), right = rect('#roadmapSide');
                const text = rect('#screenshot .feature-text'), preview = rect('#screenshot .feature-preview');
                return {
                    rails: Boolean(left.width && right.width),
                    leftGap: left.width ? text.left - left.right : null,
                    rightGap: right.width ? right.left - preview.right : null,
                    downloadLines: range.getClientRects().length,
                    headerBottom: rect('#navbar').bottom,
                    titleTop: rect('#screenshot h2').top
                };
            }""")
            assert layout['rails'] == (width >= 1600), layout
            assert all(gap is None or gap >= 0 for gap in (layout['leftGap'], layout['rightGap'])), layout
            assert layout['downloadLines'] == 1, layout
            page.screenshot(path=str(navigation / f'{folder}-{width}.png'), animations='disabled')
            entry = dict(entry=folder,width=width,title=hero_text,hero=hero_text=='一边读原文，一边问AI。',
                         release=page.locator('a.btn-primary').first.get_attribute('href')=='https://github.com/dzejy/zhi-browser/releases/latest',
                         **metrics, keyboardSection=landed, navigation=layout, errors=errors,failedResources=failed_resources)
            checks.append(entry)
            context.close()
    browser.close()
(out/'result.json').write_text(json.dumps(checks,ensure_ascii=False,indent=2),encoding='utf8')
print(json.dumps(checks,ensure_ascii=False))
if any(not all(item[k] for k in ('hero','release','fits','logo','targets','keyboardSection')) or item['errors'] or item['failedResources'] for item in checks):
    raise SystemExit(1)
