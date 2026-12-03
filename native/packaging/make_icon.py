"""Draw the MyMediathek app icon (1024x1024 PNG): a flat dark tile with a
coral play mark, the app's own colours. No gradients, no shadows.

Usage: python3 -I packaging/make_icon.py assets/icon.png
"""
import sys
from PIL import Image, ImageDraw

S = 4  # supersampling for smooth edges
N = 1024 * S
INK = (22, 23, 31, 255)
CORAL = (255, 122, 100, 255)

canvas = Image.new("RGBA", (N, N), (0, 0, 0, 0))
draw = ImageDraw.Draw(canvas)

# macOS icon grid: 824 px tile inside the 1024 px canvas.
margin = 100 * S
draw.rounded_rectangle((margin, margin, N - margin, N - margin), radius=185 * S, fill=INK)

# Play triangle with evenly rounded corners: a smaller triangle, outlined
# with a thick round stroke, placed so its visual weight sits in the middle.
cx, cy = N / 2 - 12 * S, N / 2
r = 190 * S
corner = 70 * S
points = [(cx - r * 0.62, cy - r * 0.86), (cx + r * 0.88, cy), (cx - r * 0.62, cy + r * 0.86)]
draw.polygon(points, fill=CORAL)
draw.line(points + [points[0]], fill=CORAL, width=int(corner), joint="curve")
for x, y in points:
    draw.ellipse((x - corner / 2, y - corner / 2, x + corner / 2, y + corner / 2), fill=CORAL)

canvas.resize((1024, 1024), Image.LANCZOS).save(sys.argv[1] if len(sys.argv) > 1 else "icon.png")
