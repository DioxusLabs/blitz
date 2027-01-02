# blitz-render

Python bindings for [Blitz](https://github.com/DioxusLabs/blitz), a native HTML/CSS rendering engine. HTML goes in, a PNG or raw RGBA image comes out. No browser, no GPU and no system dependencies: documents are parsed with `blitz-html` and rasterized on the CPU with `vello_cpu`.

```sh
pip install blitz-render
```

## Usage

```python
import blitz_render

html = """
<body style="margin: 0; font: 24px sans-serif">
  <h1 style="padding: 24px; color: white; background: linear-gradient(90deg, #06f, #90f)">
    Hello from Blitz
  </h1>
</body>
"""

# PNG bytes
png = blitz_render.render_png(html, width=600, scale=2)

# Raw pixels
image = blitz_render.render(html, width=600, height=400)
image.width, image.height  # (600, 400)
image.data                 # bytes: RGBA, 8 bits per channel, straight alpha
image.save("hello.png")
```

`image.data` can be handed to other libraries without copying through a file:

```python
PIL.Image.frombytes("RGBA", (image.width, image.height), image.data)
numpy.frombuffer(image.data, numpy.uint8).reshape(image.height, image.width, 4)
```

### Size and scale

`width` and `height` are the viewport size in CSS pixels, and `scale` is the number of physical pixels per CSS pixel (the device pixel ratio). The image measures `width * scale` by `height * scale` pixels.

If `height` is omitted, the image is as tall as the document. The document is then laid out against a viewport 600px tall, which is what `vh` units and percentage heights of the root element resolve against.

The image is limited to 65535 pixels in each dimension.

### Loading resources

Blitz does not access the network or the filesystem. Pass a `fetch` callback to provide the stylesheets, images and fonts that a document refers to. It receives the absolute URL of each resource and returns its content as `bytes` (`bytearray`, `memoryview` and `str` are also accepted), or `None` if the resource is unavailable.

```python
from pathlib import Path
from urllib.parse import urlparse
from urllib.request import url2pathname, urlopen

def fetch(url: str) -> bytes | None:
    if url.startswith("file://"):
        return Path(url2pathname(urlparse(url).path)).read_bytes()
    if url.startswith("https://"):
        with urlopen(url) as response:
            return response.read()
    return None

page = Path("site/index.html").resolve()
png = blitz_render.render_png(page.read_text(), base_url=page.as_uri(), fetch=fetch)
```

- `base_url` is what relative URLs are resolved against. Without it, only absolute URLs are requested.
- `data:` URLs are decoded internally and never reach the callback.
- The callback is called on the thread that called `render`, one resource at a time.
- An exception raised by the callback aborts the render and propagates out of `render`. Return `None` for a resource that should be treated as a failed load.

### Other options

| Argument | Default | |
| --- | --- | --- |
| `background` | `"white"` | CSS color painted below the document. `None` gives a transparent image. |
| `color_scheme` | `"light"` | Value of the `prefers-color-scheme` media feature: `"light"` or `"dark"`. |
| `system_fonts` | `True` | Whether the fonts installed on the system are available. |

Rendering releases the GIL, so documents can be rendered in parallel from multiple threads.

### Fonts

Text uses the fonts installed on the system. On a machine without any (a minimal container, for example), provide fonts with `@font-face` rules, served through `fetch` or embedded as `data:` URLs.

Pass `system_fonts=False` to skip loading the system's fonts. That makes rendering faster and independent of the machine it runs on, but text is then only drawn in fonts loaded with `@font-face`.

## Development

```sh
python -m venv .venv && source .venv/bin/activate
pip install maturin pytest pillow
maturin develop --release
pytest
```

`maturin build --release` builds a wheel into `target/wheels`. The extension uses Python's stable ABI, so one wheel per platform covers CPython 3.10 and later. The [Python workflow](../../.github/workflows/python.yml) builds wheels for Linux, macOS and Windows, and publishes them to PyPI when a `python-v*` tag is pushed. Publishing uses PyPI trusted publishing, which needs a trusted publisher configured on PyPI for this workflow and its `pypi` environment.

This crate is not a member of the Blitz workspace (it has its own `Cargo.lock`), so run `cargo` commands for it from this directory. There is no source distribution yet: maturin cannot package the path dependencies on the workspace crates.

## License

MIT or Apache-2.0, at your option.
