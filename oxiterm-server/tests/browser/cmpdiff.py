import sys
from PIL import Image, ImageChops
m=sys.argv[1]
a=Image.open(f'drag1_{m}.png').convert('RGB'); b=Image.open(f'drag2_{m}.png').convert('RGB')
d=ImageChops.difference(a,b).convert('L'); px=d.load(); w,h=d.size
print(m,'pixels differing >40:',sum(1 for y in range(h) for x in range(w) if px[x,y]>40), 'bbox', d.point(lambda v:255 if v>40 else 0).getbbox())
