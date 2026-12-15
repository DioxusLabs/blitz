import io
import struct
import threading

import pytest
from PIL import Image as PilImage

import blitz_render

RED_BOX = '<body style="margin:0"><div style="width:50px;height:20px;background:#f00"></div></body>'


def pixel(image: blitz_render.Image, x: int, y: int) -> tuple[int, ...]:
    offset = (y * image.width + x) * 4
    return tuple(image.data[offset : offset + 4])


def png_1x1(rgba: tuple[int, int, int, int]) -> bytes:
    out = io.BytesIO()
    PilImage.new("RGBA", (1, 1), rgba).save(out, format="PNG")
    return out.getvalue()


def test_rgba_output():
    image = blitz_render.render(RED_BOX, width=100, height=40)
    assert (image.width, image.height, image.scale) == (100, 40, 1.0)
    assert len(image.data) == 100 * 40 * 4
    assert pixel(image, 10, 10) == (255, 0, 0, 255)
    assert pixel(image, 60, 10) == (255, 255, 255, 255)
    assert pixel(image, 10, 30) == (255, 255, 255, 255)


def test_scale_multiplies_output_size():
    image = blitz_render.render(RED_BOX, width=100, height=40, scale=2)
    assert (image.width, image.height, image.scale) == (200, 80, 2.0)
    assert pixel(image, 99, 39) == (255, 0, 0, 255)
    assert pixel(image, 101, 39) == (255, 255, 255, 255)


def test_height_defaults_to_document_height():
    image = blitz_render.render(RED_BOX, width=100)
    assert (image.width, image.height) == (100, 20)
    image = blitz_render.render(RED_BOX, width=100, scale=1.5)
    assert (image.width, image.height) == (150, 30)


def test_png_output():
    png = blitz_render.render_png(RED_BOX, width=100, height=40, scale=2)
    decoded = PilImage.open(io.BytesIO(png))
    assert decoded.size == (200, 80)
    assert decoded.mode == "RGBA"
    assert decoded.getpixel((10, 10)) == (255, 0, 0, 255)
    # 2x of CSS's 96px per inch
    assert round(decoded.info["dpi"][0]) == 192

    image = blitz_render.render(RED_BOX, width=100, height=40, scale=2)
    assert image.to_png() == png


def test_save(tmp_path):
    path = tmp_path / "out.png"
    blitz_render.render(RED_BOX, width=100, height=40).save(path)
    assert PilImage.open(path).size == (100, 40)


def test_background():
    html = '<div style="width:10px;height:10px;background:rgba(0,0,255,0.5)"></div>'
    image = blitz_render.render(html, width=40, height=40, background=None)
    assert pixel(image, 35, 35) == (0, 0, 0, 0)
    r, g, b, a = pixel(image, 12, 12)
    assert (r, g, b) == (0, 0, 255) and 126 <= a <= 129

    image = blitz_render.render(html, width=40, height=40, background="#00ff00")
    assert pixel(image, 35, 35) == (0, 255, 0, 255)


def test_without_system_fonts():
    html = '<body style="margin:0;font:40px sans-serif">Hello'
    image = blitz_render.render(html, width=200, height=60, system_fonts=False)
    assert image.data == b"\xff" * len(image.data)


def test_color_scheme():
    html = """
        <style>
            body { margin: 0; background: white }
            @media (prefers-color-scheme: dark) { body { background: black } }
        </style>
    """
    assert pixel(blitz_render.render(html, width=10, height=10), 5, 5)[:3] == (255, 255, 255)
    dark = blitz_render.render(html, width=10, height=10, color_scheme="dark")
    assert pixel(dark, 5, 5)[:3] == (0, 0, 0)


def test_fetch_callback_provides_resources():
    requested = []

    def fetch(url: str):
        requested.append(url)
        if url.endswith("style.css"):
            return "@import 'imported.css'; body { margin: 0 } div { background: url(bg.png) }"
        if url.endswith("imported.css"):
            return b"div { width: 30px; height: 30px }"
        if url.endswith("bg.png"):
            return bytearray(png_1x1((0, 0, 255, 255)))
        if url.endswith("img.png"):
            return memoryview(png_1x1((0, 255, 0, 255)))
        return None

    html = """
        <link rel="stylesheet" href="style.css">
        <div></div>
        <img src="/img.png" style="display:block;width:30px;height:30px">
        <img src="missing.png">
    """
    image = blitz_render.render(
        html, width=60, height=60, base_url="https://example.com/dir/page.html", fetch=fetch
    )
    assert set(requested) == {
        "https://example.com/dir/style.css",
        "https://example.com/dir/imported.css",
        "https://example.com/dir/bg.png",
        "https://example.com/img.png",
        "https://example.com/dir/missing.png",
    }
    assert pixel(image, 15, 15) == (0, 0, 255, 255)
    assert pixel(image, 15, 45) == (0, 255, 0, 255)
    assert pixel(image, 45, 15) == (255, 255, 255, 255)


def test_data_urls_do_not_call_fetch():
    import base64

    src = "data:image/png;base64," + base64.b64encode(png_1x1((0, 255, 0, 255))).decode()
    html = f'<body style="margin:0"><img src="{src}" style="display:block;width:20px;height:20px">'

    def fetch(url: str):
        raise AssertionError(f"unexpected fetch of {url}")

    for callback in (fetch, None):
        image = blitz_render.render(html, width=20, height=20, fetch=callback)
        assert pixel(image, 10, 10) == (0, 255, 0, 255)


def test_fetch_exception_propagates():
    calls = []

    def fetch(url: str):
        calls.append(url)
        raise KeyError(url)

    html = '<img src="https://example.com/a.png"><img src="https://example.com/b.png">'
    with pytest.raises(KeyError):
        blitz_render.render(html, fetch=fetch)
    assert len(calls) == 1


def test_fetch_wrong_return_type():
    with pytest.raises(TypeError, match="fetch callback must return"):
        blitz_render.render('<img src="https://example.com/a.png">', fetch=lambda url: 42)


def test_fetch_runs_on_calling_thread_and_releases_gil():
    thread_ids = []
    other_ran = threading.Event()

    def fetch(url: str):
        thread_ids.append(threading.get_ident())
        # Another Python thread can only run this if rendering doesn't hold the GIL
        threading.Thread(target=other_ran.set).start()
        assert other_ran.wait(timeout=10)
        return None

    blitz_render.render('<img src="https://example.com/a.png">', fetch=fetch)
    assert thread_ids == [threading.get_ident()]


@pytest.mark.parametrize(
    "kwargs",
    [
        {"width": 0},
        {"height": 0},
        {"scale": 0},
        {"scale": float("nan")},
        {"width": 40000, "scale": 2},
        {"height": 70000},
        {"base_url": "not a url"},
        {"background": "not-a-color"},
        {"color_scheme": "sepia"},
        {"fetch": "not callable"},
    ],
)
def test_invalid_arguments(kwargs):
    with pytest.raises(ValueError):
        blitz_render.render(RED_BOX, **kwargs)


def test_document_too_tall():
    html = '<div style="height:70000px"></div>'
    with pytest.raises(ValueError, match="tall"):
        blitz_render.render(html, width=10)
    assert blitz_render.render(html, width=10, height=10).height == 10


def test_png_header_dimensions():
    png = blitz_render.render_png(RED_BOX, width=33, height=7)
    assert png[:8] == b"\x89PNG\r\n\x1a\n"
    assert struct.unpack(">II", png[16:24]) == (33, 7)
