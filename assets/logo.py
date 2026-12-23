"""Draws the logo files. Everything is on a 64 unit grid."""
from PIL import Image, ImageDraw, ImageFont
NIGHT=(15,20,32); PANEL=(24,31,47); LINE=(52,63,88); AMBER=(255,181,71); MINT=(74,222,156); TEXT=(242,244,248); MUTED=(143,155,179)
K=8
def bubble(d,x,y,w,u,fill,eyes,small=False):
    """Speech bubble with two carets as eyes, w units wide."""
    f=w/44*u; p=lambda a,b:(x*u+a*f,y*u+b*f)
    d.rounded_rectangle([p(0,0),p(44,32)],11*f,fill=fill)
    d.polygon([p(9,28),p(9,42),p(23,30)],fill=fill)
    t=(5.4 if small else 4.2)*f
    for cx in (13.5,30.5):
        pts=[p(cx-5.5,20),p(cx,12.5),p(cx+5.5,20)]
        d.line(pts,fill=eyes,width=round(t),joint='curve')
        for a,b in pts: d.ellipse([a-t/2,b-t/2,a+t/2,b+t/2],fill=eyes)
def icon(n):
    s=n*K; im=Image.new('RGBA',(s,s),(0,0,0,0)); d=ImageDraw.Draw(im); u=s/64
    small=n<=32
    d.rounded_rectangle([1*u,1*u,63*u,63*u],15*u,fill=NIGHT+(255,))
    if small: bubble(d,7,10,50,u,AMBER,NIGHT,True)
    else:
        # a second chat behind the first: on top of everything
        bubble(d,17,8.5,38,u,LINE,LINE); bubble(d,9,17,42,u,AMBER,NIGHT)
    return im.resize((n,n),Image.LANCZOS)
def mark(w,fill,eyes=NIGHT):
    k=4; im=Image.new('RGBA',(w*k,round(w*k*42/44)+k),(0,0,0,0)); bubble(ImageDraw.Draw(im),0,0,44,w*k/44,fill,eyes); return im.resize((w,im.height//k),Image.LANCZOS)
def font(size,weight='SemiBold'):
    f=ImageFont.truetype('C:/Windows/Fonts/bahnschrift.ttf',size); f.set_variation_by_name(weight); return f
def wordmark(h,color):
    f=font(round(h*.62)); m=mark(h,AMBER); t='Claude Everywhere'; l,tp,r,b=f.getbbox(t)
    im=Image.new('RGBA',(h+round(h*.3)+r+6,m.height),(0,0,0,0)); im.alpha_composite(m,(0,0))
    ImageDraw.Draw(im).text((h+round(h*.3),round(h*32/44/2)),t,font=f,fill=color,anchor='lm'); return im
def social():
    """Preview picture for GitHub (Settings, Social preview)."""
    im=Image.new('RGB',(1280,640),NIGHT); d=ImageDraw.Draw(im); u=6.2
    big=Image.new('RGBA',(1280*2,640*2),(0,0,0,0)); b=ImageDraw.Draw(big)
    bubble(b,14,8,40,u*2,LINE,LINE); bubble(b,8,16.5,42,u*2,AMBER,NIGHT)
    big=big.resize((1280,640),Image.LANCZOS); im.paste(big,(40,90),big)
    d.text((470,215),'Claude Everywhere',font=font(84),fill=TEXT,anchor='lm')
    d.text((472,310),'Keep playing while Claude works.',font=font(40,'Regular'),fill=MUTED,anchor='lm')
    d.text((472,366),'Answer without leaving the game.',font=font(40,'Regular'),fill=MUTED,anchor='lm')
    m=mark(44,AMBER); im.paste(m,(472,425),m); d.text((530,441),'has a question',font=font(30,'Regular'),fill=AMBER,anchor='lm')
    m=mark(44,MINT); im.paste(m,(780,425),m); d.text((838,441),'is done',font=font(30,'Regular'),fill=MINT,anchor='lm')
    return im
if __name__=='__main__':
    # Run in the assets folder.
    sizes=[256,128,64,48,32,24,16]; ims=[icon(n) for n in sizes]
    ims[0].save('claude-everywhere.ico',sizes=[(n,n) for n in sizes],append_images=ims[1:])
    icon(512).save('icon.png',optimize=True)
    wordmark(112,NIGHT).save('wordmark-light.png',optimize=True); wordmark(112,TEXT).save('wordmark-dark.png',optimize=True)
    social().save('social-preview.png',optimize=True)
    for n,f in ((55,'wizard-small'),(110,'wizard-small-2x')):
        b=Image.new('RGB',(n,n),(255,255,255)); i=icon(n); b.paste(i,(0,0),i); b.save(f+'.bmp')
