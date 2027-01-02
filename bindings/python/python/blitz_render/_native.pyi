from collections.abc import Callable
from os import PathLike
from typing import Literal, TypeAlias, final

__version__: str

FetchCallback: TypeAlias = Callable[[str], bytes | bytearray | memoryview | str | None]
"""Called with the absolute URL of each resource the document needs.

Return the resource's content, or ``None`` if it is unavailable.
"""

@final
class Image:
    """A rendered image: 8-bit RGBA pixels with straight (non-premultiplied) alpha."""

    @property
    def width(self) -> int:
        """Width in physical pixels."""
    @property
    def height(self) -> int:
        """Height in physical pixels."""
    @property
    def scale(self) -> float:
        """The number of physical pixels per CSS pixel that the image was rendered at."""
    @property
    def data(self) -> bytes:
        """The pixels as ``width * height * 4`` bytes: RGBA, row by row from the top."""
    def to_png(self) -> bytes:
        """Encode the image as a PNG."""
    def save(self, path: str | PathLike[str]) -> None:
        """Encode the image as a PNG and write it to ``path``."""

def render(
    html: str,
    *,
    width: int = 800,
    height: int | None = None,
    scale: float = 1.0,
    base_url: str | None = None,
    fetch: FetchCallback | None = None,
    background: str | None = "white",
    color_scheme: Literal["light", "dark"] = "light",
    system_fonts: bool = True,
) -> Image:
    """Render an HTML document to an RGBA image.

    :param html: The HTML source of the document.
    :param width: Viewport width in CSS pixels.
    :param height: Viewport height in CSS pixels. If ``None``, the document is laid out
        against a viewport 600px tall and the image is as tall as the document.
    :param scale: Physical pixels per CSS pixel. The image measures ``width * scale`` by
        ``height * scale`` pixels.
    :param base_url: The URL that relative URLs in the document are resolved against.
        Without it, resources referenced by a relative URL are not loaded.
    :param fetch: Provides the document's resources (stylesheets, images, fonts).
        ``data:`` URLs are decoded without calling it. An exception raised by the callback
        aborts the render and is re-raised.
    :param background: A CSS color painted below the document, or ``None`` for a
        transparent image.
    :param color_scheme: The value of the ``prefers-color-scheme`` media feature.
    :param system_fonts: Whether the fonts installed on the system are available. If
        ``False``, text is only drawn in fonts that the document loads with ``@font-face``.
    :raises ValueError: If an argument is invalid or the image would exceed 65535 pixels
        in either dimension.
    """

def render_png(
    html: str,
    *,
    width: int = 800,
    height: int | None = None,
    scale: float = 1.0,
    base_url: str | None = None,
    fetch: FetchCallback | None = None,
    background: str | None = "white",
    color_scheme: Literal["light", "dark"] = "light",
    system_fonts: bool = True,
) -> bytes:
    """Render an HTML document to a PNG.

    Takes the same arguments as :func:`render`.
    """
