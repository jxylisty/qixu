"""Headless Edge UI smoke test. Uses a fake IPC layer and the built dist/."""

import json
from pathlib import Path, PureWindowsPath

from playwright.sync_api import expect, sync_playwright

root = Path(__file__).resolve().parent
fixture = PureWindowsPath(r"C:\QixuFixture")
left = fixture / "Left"
right = fixture / "Right"


def check(cond):
    for _ in range(40):
        if cond():
            return
        page.wait_for_timeout(100)
    raise AssertionError("condition timed out")


def navigate(path):
    page.keyboard.press("Control+l")
    page.locator("input.address").fill(str(path))
    page.keyboard.press("Enter")
    expect(page.locator(".focused h1")).to_have_attribute("title", str(path))


def item(panel, name):
    return panel.locator(".entry").filter(has=page.get_by_text(name, exact=True))


def drag(src, dst, copy):
    src.scroll_into_view_if_needed()
    s = src.bounding_box()
    d = dst.bounding_box()
    mouse = page.mouse
    if copy:
        page.keyboard.down("Control")
    mouse.move(s["x"] + 26, s["y"] + 15)
    mouse.down()
    mouse.move(s["x"] + 46, s["y"] + 16, steps=3)
    page.locator(".dragGhost").wait_for()
    mouse.move(d["x"] + d["width"] * 0.52, d["y"] + d["height"] * 0.68, steps=6)
    mouse.up()
    if copy:
        page.keyboard.up("Control")


def run():
    global page
    with sync_playwright() as pw:
        from functools import partial
        from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
        from threading import Thread

        class Handler(SimpleHTTPRequestHandler):
            def log_message(self, *args):
                pass

        server = ThreadingHTTPServer(
            ("127.0.0.1", 0), partial(Handler, directory=str(root.parent / "dist"))
        )
        Thread(target=server.serve_forever, daemon=True).start()
        browser = pw.chromium.launch(
            channel="msedge",
            headless=True,
            args=["--disable-gpu", "--disable-extensions"],
        )
        page = browser.new_page(viewport={"width": 1320, "height": 850})
        page.add_init_script(
            script="window.rootDir="
            + json.dumps(str(fixture))
            + ";\n"
            + (root / "workspace-ipc.js").read_text(encoding="utf8")
        )
        page.route(
            "**/cover.png",
            lambda route: route.fulfill(path=root.parent / "src-tauri/icons/icon.png"),
        )
        page.goto("http://127.0.0.1:" + str(server.server_port))
        page.set_default_timeout(4500)
        expect.set_options(timeout=5000)
        page.on("pageerror", lambda exc: print("PAGE ERROR", exc))
        try:
            page.bring_to_front()
            page.locator(".filePanel").first.wait_for()
            print(
                "view",
                page.locator("h1").all_text_contents(),
                page.evaluate("document.hasFocus()"),
            )
            panels = page.locator(".filePanel")
            l = page.locator('[data-panel="0"]')
            r = page.locator('[data-panel="1"]')
            key = page.keyboard.press
            expect(panels).to_have_count(1)
            item(l, "common.md").click()
            expect(page.locator(".previewPane article")).to_contain_text("Hello")
            expect(l.locator(".pair img")).to_have_count(2)
            key("Control+Backslash")
            expect(panels).to_have_count(2)
            key("Control+Shift+ArrowRight")
            navigate(right)
            item(r, "only.txt").click()
            expect(l.locator(".selected")).to_contain_text("common.md")
            key("Control+t")
            expect(r.locator(".tabItem")).to_have_count(2)
            item(r, "Inbox").dblclick()
            expect(r.locator("h1")).to_have_text("Inbox")
            expect(l.locator("h1")).to_have_text("Left")
            key("Alt+ArrowLeft")
            expect(r.locator("h1")).to_have_text("Right")
            key("Alt+ArrowRight")
            expect(r.locator("h1")).to_have_text("Inbox")
            r.locator(".tabItem").first.click()
            expect(r.locator("h1")).to_have_text("Right")
            key("Control+Shift+o")
            expect(page.locator(".filePanel").first).to_have_attribute(
                "data-panel", "1"
            )
            key("Control+Shift+o")
            expect(page.locator(".filePanel").first).to_have_attribute(
                "data-panel", "0"
            )
            print(
                "PASS single, preview, independent navigation, tabs, swap, selections"
            )
            page.get_by_title("比较左右目录").click()
            for name, result in [("diff.txt", "不同"), ("common.md", "一致")]:
                row = page.locator(".compare-row").filter(has_text=name)
                row.get_by_text("比对内容").click()
                expect(row.locator(".compare-result")).to_contain_text(result)
            expect(page.locator(".compare-list")).to_contain_text("仅右侧")
            key("Escape")
            print("PASS directory compare + content")
            item(l, "copy.txt").click()
            item(l, "other.txt").click(modifiers=["Control"])
            drag(item(l, "copy.txt"), item(r, "Inbox"), True)
            check(lambda: page.evaluate("ops.length") == 1)
            req = page.evaluate("ops[0]")
            assert (
                req["kind"] == "copy"
                and req["dest_dir"] == str(right / "Inbox")
                and set(req["sources"])
                == {str(left / "other.txt"), str(left / "copy.txt")}
            ), req
            drag(item(r, "move.txt"), l.locator(".fileArea"), False)
            check(lambda: page.evaluate("ops.length") == 2)
            req = page.evaluate("ops[1]")
            assert (
                req["kind"] == "move"
                and req["dest_dir"] == str(left)
                and req["sources"] == [str(right / "move.txt")]
            ), req
            print("PASS drag copy and move IPC requests")
            item(l, "copy.txt").click()
            key("Control+c")
            key("Control+Shift+ArrowRight")
            key("Control+v")
            check(lambda: page.evaluate("ops.length") == 3)
            assert page.evaluate("ops[2].kind") == "copy"
            item(r, "move.txt").click()
            key("Control+x")
            key("Control+Shift+ArrowLeft")
            key("Control+v")
            check(lambda: page.evaluate("ops.length") == 4)
            assert page.evaluate("ops[3].kind") == "move"
            key("Control+z")
            check(lambda: page.evaluate("undos") == 1)
            print("PASS copy/cut, paste, undo dispatch")
            item(l, "assets.zip").dblclick()
            item(l, "notes").wait_for()
            expect(l.locator(".thumb.image img")).to_have_count(1)
            l.get_by_title("包内目录树").click()
            page.locator(".zipTree").get_by_text("source").click()
            item(l, "main.rs").dblclick()
            expect(page.locator(".viewer article")).to_contain_text("fn main")
            key("Escape")
            key("Backspace")
            item(l, "notes").wait_for()
            page.locator(".search input").fill("readme")
            item(l, "readme.md").dblclick()
            expect(page.locator(".viewer article")).to_contain_text("Qixu ZIP")
            expect(page.locator(".viewer")).not_to_contain_text("定位")
            key("Escape")
            print("PASS ZIP image, folder tree, code, search, markdown")
            l.get_by_title("提取 ZIP").click()
            expect(l.locator(".popover")).to_contain_text("提取所选 (1)")
            l.locator(".popover").get_by_text("提取所选 (1)").click()
            page.get_by_text("自动改名并提取").click()
            check(lambda: page.evaluate("extractions.length") == 1)
            assert page.evaluate("extractions[0].selected") == [
                str(left / "assets.zip") + "!/notes/readme.md"
            ]
            assert page.evaluate("extractions[0].dest") == str(right)
            print("PASS single item extraction dispatch")
            navigate(left)
            key("Control+Shift+ArrowLeft")
            navigate(fixture / "Gallery")
            area = l.locator(".fileScroll")
            expect(l.locator(".counter")).to_contain_text("320")
            l.locator(".pair img").first.wait_for()
            assert 0 < l.locator(".entry").count() < 50
            for ratio in [0.3, 0.6, 1]:
                area.evaluate("(el,r)=>el.scrollTop=r*el.scrollHeight", ratio)
                page.wait_for_timeout(170)
            expect(item(l, "Pics-0319").locator("img")).to_have_count(2)
            print("PASS 320 directories, visible tiles", l.locator(".entry").count())
            page.get_by_title("文件夹封面", exact=True).click()
            page.get_by_text("单张封面", exact=True).click()
            expect(item(l, "Pics-0319").locator("img")).to_have_count(1)
            page.get_by_title("文件夹封面", exact=True).click()
            page.get_by_text("关闭封面", exact=True).click()
            expect(l.locator(".folderArt")).to_have_count(0)
            page.get_by_title("文件夹封面", exact=True).click()
            page.get_by_text("叠放封面", exact=True).click()
            navigate(left)
            key("Control+Shift+ArrowLeft")
            divider = page.locator(".divider").bounding_box()
            page.mouse.move(divider["x"] + 3, divider["y"] + 50)
            page.mouse.down()
            page.mouse.move(divider["x"] + 80, divider["y"] + 50, steps=5)
            page.mouse.up()
            ratio = page.locator(".divider").get_attribute("aria-valuenow")
            assert int(ratio) > 50
            page.wait_for_timeout(350)
            page.reload()
            expect(panels).to_have_count(2)
            expect(l.locator("h1")).to_have_text("Left")
            expect(r.locator("h1")).to_have_text("Right")
            expect(r.locator(".tabItem")).to_have_count(2)
            expect(page.locator(".divider")).to_have_attribute("aria-valuenow", ratio)
            key("Control+Backslash")
            expect(panels).to_have_count(1)
            item(l, "Photo").dblclick()
            item(l, "sample.txt").wait_for()
            key("Backspace")
            item(l, "assets.zip").wait_for()
            print("PASS layout restore and single-panel return")
        finally:
            browser.close()
            server.shutdown()
            server.server_close()


if __name__ == "__main__":
    run()
