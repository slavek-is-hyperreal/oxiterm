import sys
from PIL import Image, ImageChops
m=sys.argv[1]
a=Image.open(f'drag1_{m}.png').convert('RGB'); b=Image.open(f'drag2_{m}.png').convert('RGB')
d=ImageChops.difference(a,b).convert('L'); px=d.load()
# emoji cell block around the window title: find the max 40x20 window with differences
best=0
for y in range(0,d.height-20,5):
  for x in range(0,d.width-40,5):
    n=sum(1 for yy in range(y,y+20) for xx in range(x,x+40) if px[xx,yy]>40)
    best=max(best,n)
print(m,'worst 40x20 block diff pixels:',best)
