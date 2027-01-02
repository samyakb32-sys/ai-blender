"""Skins round lines, and new skins of even squares: see form.py.
Run: blender -b --python skin.py -- skin4.blend"""
import bpy,math,sys,os
from mathutils import Vector
out=sys.argv[-1]
bpy.ops.wm.read_factory_settings(use_empty=True)
sc=bpy.context.scene; sc.render.fps=24
FRAMES=(1,)
red=bpy.data.materials.new('red')
n=[0]
def thing(name,V,E,F,t,**k):
    """One thing with one modifier, next to the last one."""
    m=bpy.data.meshes.new(name); m.from_pydata(V,E,F); m.materials.append(red); o=bpy.data.objects.new(name,m); sc.collection.objects.link(o)
    o.location=(n[0]%8*6,n[0]//8*6,0); n[0]+=1; bpy.context.view_layer.objects.active=o
    d=o.modifiers.new('mod',t)
    for a,v in k.items(): setattr(d,a,v)
    return o
def skin(name,V,E,R=.25,root=0,**k):
    o=thing('skin_'+name,V,E,[],'SKIN',**k)
    for i,s in enumerate(o.data.skin_vertices[0].data):
        r=R[i] if isinstance(R,list) else R; s.radius=r if isinstance(r,tuple) else (r,r); s.use_root=i in (root if isinstance(root,tuple) else (root,))
    return o
L=[(0,0,0),(0,0,1),(1,0,1),(1,1,1.3),(.5,1.5,2)]; C=[(0,1),(1,2),(2,3),(3,4)]; T=[(0,0,0),(0,0,1),(1,0,1.5),(-1,0,1.5)]; B=[(0,1),(1,2),(1,3)]
skin('one',L[:2],C[:1]); skin('lean',[(0,0,0),(1,.5,.7)],C[:1],[(.1,.2),(.3,.15)]); skin('back',[(0,0,0),(1,.5,.7)],C[:1],[(.1,.2),(.3,.15)],root=1)
skin('bend',L,C,[(.1,.2),(.2,.1),(.15,.15),(.1,.2),(.05,.1)]); skin('middle',L,C,root=2); skin('last',L,C,root=4); skin('dot',L[:1],[]); skin('fat',L[:2],C[:1],[.1,.3]); skin('flat',L[:2],C[:1],[(.1,.3),(.2,.1)])
skin('fork',T,B); skin('soft',T,B,branch_smoothing=.7); skin('forkroot',T,B,root=1); skin('thin',T,B,.1); skin('tight',[(0,0,0),(0,0,1),(.5,0,2),(-.5,0,2)],B,.2)
skin('ring',[(0,0,0),(1,0,0),(1,1,0),(0,1,0)],[(0,1),(1,2),(2,3),(3,0)],.2); skin('star',[(0,0,0),(0,0,1),(1,0,0),(-1,0,0),(0,0,-1),(0,1,0)],[(0,i) for i in range(1,6)])
skin('two',[(0,0,0),(0,0,1),(3,0,0),(3,0,1)],[(0,1),(2,3)],root=(0,2))
P=[(0,0,0),(0,.1,1),(.1,0,2),(.7,.2,2.6),(1.2,.1,2.7),(-.6,.3,2.7),(-1,.2,3.4),(.1,.2,3)]; skin('tree',P,[(0,1),(1,2),(2,3),(3,4),(2,5),(5,6),(2,7)],[.3,.22,.18,.1,.05,.1,.05,.08],branch_smoothing=.3)
o=skin('half',[(0,0,0),(0,0,1),(1,.2,1.4),(1.5,.3,1)],C[:3],.15); o.modifiers.clear(); a=o.modifiers.new('mirror','MIRROR'); o.modifiers.new('mod','SKIN')
for i,s in enumerate(o.data.skin_vertices[0].data): s.radius=(.15,.15); s.use_root=i==0
b=o.modifiers.new('sub','SUBSURF'); b.render_levels=b.levels=1
def box(c,s): return [tuple(c[i]+s*(1 if b>>i&1 else -1) for i in range(3)) for b in range(8)]
F=[(0,2,3,1),(4,5,7,6),(0,1,5,4),(2,6,7,3),(0,4,6,2),(1,3,7,5)]; G=F+[tuple(i+8 for i in f) for f in F]
def shape(f,**k):
    f(**k); o=bpy.context.object; m=o.data; r=[tuple(v.co) for v in m.vertices],[tuple(p.vertices) for p in m.polygons]; bpy.data.objects.remove(o); return r
ball=shape(bpy.ops.mesh.primitive_uv_sphere_add,segments=16,ring_count=9,radius=1); ape=shape(bpy.ops.mesh.primitive_monkey_add); ring=shape(bpy.ops.mesh.primitive_torus_add,major_segments=20,minor_segments=8)
both=box((0,0,0),.5)+box((.53,.31,.22),.5); tilt=[(.9*x+.2*y,.97*y-.13*x+.1*z,z-.17*y) for x,y,z in box((.03,.01,.02),.7)]
for s,(V,F_) in dict(box=(tilt,F),ball=ball,ring=ring,both=(both,G)).items():
    for m in ('BLOCKS','SMOOTH','SHARP'): thing('re_'+s+m,V,[],F_,'REMESH',mode=m,octree_depth=4,scale=.87)
    thing('re_'+s+'VOXEL',V,[],F_,'REMESH',mode='VOXEL',voxel_size=.13)
thing('re_small',ball[0]+box((1.6,0,0),.2),[],ball[1]+[tuple(i+len(ball[0]) for i in f) for f in F],'REMESH',mode='SMOOTH',octree_depth=4,threshold=.2)
thing('re_apeVOXEL',*[ape[0],[],ape[1]],'REMESH',mode='VOXEL',voxel_size=.1)
thing('re_apeSMOOTH',*[ape[0],[],ape[1]],'REMESH',mode='SMOOTH',octree_depth=4)
bpy.ops.wm.save_as_mainfile(filepath=os.path.abspath(out),compress=True)
import json
def truth(frame):
    sc.frame_set(frame); dg=bpy.context.evaluated_depsgraph_get(); r={}
    for i in dg.object_instances:
        ob=i.object
        if i.is_instance and i.parent.name==ob.name: continue
        n=ob.name if not i.is_instance else i.parent.name+'/'+ob.name
        x={'type':ob.type,'m':[list(q) for q in i.matrix_world]}
        if ob.type in('MESH','CURVE','FONT') and not ob.name.startswith('way'):
            me=ob.to_mesh()
            if me and len(me.vertices):
                w=[i.matrix_world@v.co for v in me.vertices]
                x['min']=[min(p[k] for p in w) for k in range(3)]; x['max']=[max(p[k] for p in w) for k in range(3)]
                x['verts']=len(w); x['faces']=len(me.polygons); me.calc_loop_triangles(); T=[[w[k] for k in t.vertices] for t in me.loop_triangles]; x['area']=sum((b-a).cross(c-a).length/2 for a,b,c in T)
                x['volume']=sum(a.dot(b.cross(c))/6 for a,b,c in T); x['pts']=[c for p in w for c in p]; x['mean']=[sum(p[k] for p in w)/len(w) for k in range(3)]
            ob.to_mesh_clear()
        r[n]=x
    return r
def short(x):
    if isinstance(x,float): return round(x,5)
    if isinstance(x,dict): return {k:short(v) for k,v in x.items()}
    return [short(v) for v in x] if isinstance(x,list) else x
json.dump(short({'fps':sc.render.fps/sc.render.fps_base,'first':sc.frame_start,'frames':{f:truth(f) for f in FRAMES}}),open(out+'.json','w'),separators=(',',':'))
