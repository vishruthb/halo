"""Assemble the private preview or a static Hugging Face Space without publishing.

Use python competition/space/build.py OUTPUT_DIRECTORY with markdown-it-py.
The output directory is outside the checkout. No build tool runs on the Space.
"""

import argparse
import re
import shutil
import subprocess
from pathlib import Path

from markdown_it import MarkdownIt

HERE = Path(__file__).resolve().parent
COMPETITION = HERE.parent


def appendix(page: str) -> str:
    """Render the full report with the home page's typography and accessible table scrolling."""
    head = page.split("<body", 1)[0]
    head = re.sub(r"<title>.*?</title>", "<title>Clashling Alpha technical appendix</title>", head)
    head = head.replace(
        "</style>",
        """
    main, header, footer { max-width: 880px }
    main { overflow-wrap: anywhere; padding: 40px 0 }
    main p, main ul, main ol, main pre, .scroll { margin-block: 16px }
    h2 { font-size: clamp(26px, 3vw, 36px); margin-top: 48px; scroll-margin: 20px }
    h3 { margin-top: 32px }
    .scroll { overflow-x: auto }
    tr > :first-child { width: auto; text-align: left }
    th, td { min-width: 112px; text-align: left; padding-right: 16px }
    table { font-size: 15px; overflow-wrap: normal }
    summary { font-weight: 600; cursor: pointer }
    details { background: var(--cb-surface); padding: 16px 24px; border-radius: 16px; margin: 24px 0 }
    details a { display: block; margin-top: 8px }
    </style>""",
    )
    source = (COMPETITION / "WRITEUP.md").read_text(encoding="utf-8")
    body = MarkdownIt("commonmark", {"html": False}).enable("table").render(source)
    body = body.replace("<table>", '<div class="scroll" tabindex="0"><table>').replace("</table>", "</table></div>")
    links = []
    for index, label in enumerate(re.findall("<h2>(.*?)</h2>", body)):
        body = body.replace(f"<h2>{label}</h2>", f'<h2 id="section-{index}">{label}</h2>', 1)
        links.append(f'<a href="#section-{index}">{label}</a>')
    contents = f"<details><summary>Sections</summary>{''.join(links)}</details>"
    body = body.replace("</h1>", "</h1>" + contents, 1)
    return (
        head
        + '<body id="top"><header><a href="index.html">Clashling Alpha</a>Technical appendix</header>'
        + f"<main>{body}</main>"
        + '<footer><a href="index.html">Back to the study</a><a href="#top">Back to top</a></footer></body></html>\n'
    )


def preview_clips(folder: Path, clips: Path, page: str) -> None:
    """Keep private recording files separate from the static Space and the checkout."""
    if folder.name != "private-preview":
        raise ValueError("The local recordings belong in a separate private-preview folder.")
    media = folder / "media"
    media.mkdir(exist_ok=True)
    for i, suffix in ((2, "2star-56"), (6, "0star-45"), (1, "2star-50")):
        candidates = list(clips.glob(f"{i}-*-{suffix}.mp4"))
        if len(candidates) != 1 or candidates[0].is_symlink():
            raise ValueError(f"Expected exactly one local recording for clip {i}, ending in {suffix}.mp4")
        target = media / f"{i}.mp4"
        shutil.copyfile(candidates[0], target)
        subprocess.run(
            [
                "ffmpeg",
                "-v",
                "error",
                "-y",
                "-ss",
                "2.2",
                "-i",
                str(target),
                "-frames:v",
                "1",
                "-q:v",
                "2",
                str(media / f"{i}.jpg"),
            ],
            check=True,
        )
    gallery = (HERE / "recordings.html").read_text(encoding="utf-8")
    css, hero, content = gallery.split("<!-- clips -->")
    chart_start = page.index('      <figure aria-label="Results on 14 bases outside the training set">')
    chart_end = page.index("</figure>", chart_start) + len("</figure>")
    chart = page[chart_start:chart_end]
    page = page[:chart_start] + hero + page[chart_end:]
    table = '<table aria-label="Average results on the same 14 test bases">'
    page = page.replace(table, chart + "\n        " + table, 1)
    page = page.replace("</style>", css + "</style>", 1)
    page = page.replace('<a href="#results">Results</a>', '<a href="#raids">Raids</a><a href="#results">Results</a>')
    page = page.replace('<section class="chapter" id="results">', content + '<section class="chapter" id="results">')
    (folder / "index.html").write_text(page, encoding="utf-8")


def build(folder: Path, clips: Path | None = None) -> None:
    folder = folder.resolve()
    if folder.is_relative_to(COMPETITION.parent):
        raise ValueError("Choose a build directory outside the checkout.")
    if (clips and folder.name != "private-preview") or (not clips and (folder / "media").exists()):
        raise ValueError("Use separate folders for the public writeup and the private recording preview.")
    folder.mkdir(parents=True, exist_ok=True)
    for name in ("index.html", "README.md", "thumbnail.png"):
        shutil.copyfile(HERE / name, folder / name)
    for name in ("scores.csv", "assigned-dev.csv"):
        shutil.copyfile(COMPETITION / "cocsim" / "evidence" / name, folder / name)
    page = (HERE / "index.html").read_text(encoding="utf-8")
    (folder / "research.html").write_text(appendix(page), encoding="utf-8")
    if clips:
        preview_clips(folder, clips, page)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--preview-clips", type=Path, help="Local footage for a separate private-preview directory")
    args = parser.parse_args()
    build(args.output, args.preview_clips)
