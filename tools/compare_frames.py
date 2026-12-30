import os, sys
exec(open(os.path.join(os.path.dirname(os.path.abspath(sys.argv[0])), 'pngdiff.py')).read().split('def main')[0])
a_dir, b_dir = sys.argv[1:3]
for n in sorted(os.listdir(a_dir)):
    if not n.endswith('.png'): continue
    w,h,a=read_png(a_dir+'/'+n); _,_,b=read_png(b_dir+'/'+n)
    d=[abs(p[3]-q[3]) for p,q in zip(a,b)]
    c=[max(abs(i-j) for i,j in zip(p[:3],q[:3])) for p,q in zip(a,b) if p[3]==255 and q[3]==255]
    print(n,'alpha: max',max(d),'over 64:',sum(x>64 for x in d),'| solid colour max',max(c or [0]),'| covered',round(sum(p[3]/255 for p in a)),round(sum(p[3]/255 for p in b)))
