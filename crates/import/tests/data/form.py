"""Modifiers that move points, each on a shape that is nowhere the same: see plain.py.
Run: blender -b --python form.py -- form4.blend"""
import bpy,math,sys,os
from mathutils import Vector
out=sys.argv[-1]
bpy.ops.wm.read_factory_settings(use_empty=True)
sc=bpy.context.scene
def link(o): sc.collection.objects.link(o); return o
def mat(n,col,rough=.5,metal=0.,**k):
    m=bpy.data.materials.new(n); m.use_nodes=True
    b=[x for x in m.node_tree.nodes if x.type=='BSDF_PRINCIPLED'][0]
    b.inputs['Base Color'].default_value=col; b.inputs['Roughness'].default_value=rough; b.inputs['Metallic'].default_value=metal
    for a,v in k.items(): b.inputs[a.replace('_',' ')].default_value=v
    return m,b
def prim(f,name,m,loc,**k):
    getattr(bpy.ops.mesh,f)(location=loc,**k); o=bpy.context.object; o.name=name; o.data.name=name+'_data'
    for x in (m if isinstance(m,list) else [m]): o.data.materials.append(x)
    return o


FRAMES=(1,9,20)
sc.frame_end=24
red,_=mat('red',(.8,.05,.03,1),.3)
bpy.context.scene.render.fps=24
row=[0,0]
def md(n,t,f='primitive_uv_sphere_add',setup=None,k2=dict(segments=10,ring_count=7,radius=1),**k):
    """A thing of its own shape with one modifier, next to the last one."""
    o=prim(f,n,red,(row[0]*4,row[1]*4,0),**k2); row[0]+=1
    if row[0]>7: row[0]=0; row[1]+=1
    for v in o.data.vertices: v.co=(v.co.x*.5+.1,v.co.y*.3-.05,v.co.z*.8+.2+.1*v.co.x)
    g=o.vertex_groups.new(name='half')
    for v in o.data.vertices: g.add([v.index],max(0,min(1,.5+v.co.z)),'REPLACE')
    m=o.modifiers.new('mod',t)
    for a,v in k.items(): setattr(m,a,v)
    if setup: setup(o,m)
    return o,m
def new(n,d,at,rot=(0,0,0),sc=(1,1,1)):
    e=link(bpy.data.objects.new(n,d)); e.location=at; e.rotation_euler=rot; e.scale=sc; return e
def near(o,d): return [a+b for a,b in zip(o.location,d)]
# bend, and the others with limits, groups and about another thing
for ax in 'XYZ':
    md('bend'+ax,'SIMPLE_DEFORM',deform_method='BEND',angle=1.3,deform_axis=ax)
    md('bendl'+ax,'SIMPLE_DEFORM',deform_method='BEND',angle=-.9,deform_axis=ax,limits=(.2,.7))
for h in ('TWIST','TAPER','STRETCH'): md(h.lower(),'SIMPLE_DEFORM',deform_method=h,angle=.8,factor=.6,deform_axis='Y',limits=(.1,.8),vertex_group='half',invert_vertex_group=h=='TAPER')
md('lock','SIMPLE_DEFORM',deform_method='TAPER',factor=.8,deform_axis='Z',lock_x=True)
md('about','SIMPLE_DEFORM',deform_method='BEND',angle=1.,deform_axis='Z',setup=lambda o,m: setattr(m,'origin',new('about_',None,near(o,(.3,.2,.1)),(.2,.3,.4))))
# ball, cylinder, box
for c in ('SPHERE','CYLINDER','CUBOID'):
    md('cast_'+c,'CAST',cast_type=c,factor=.7); md('castr_'+c,'CAST',cast_type=c,factor=.7,radius=.75,use_z=False); md('casts_'+c,'CAST',cast_type=c,factor=1.4,size=.9,use_radius_as_size=False,vertex_group='half')
md('casto','CAST',factor=.5,use_transform=True,setup=lambda o,m: setattr(m,'object',new('casto_',None,near(o,(.3,.2,.1)),(.2,.3,.4),(1.5,1,1))))
md('casto2','CAST',factor=.5,setup=lambda o,m: setattr(m,'object',new('casto2_',None,near(o,(.3,.2,.1)),(.2,.3,.4),(1.5,1,1))))
# out along something
for d in ('NORMAL','X','Z'): md('disp_'+d,'DISPLACE',direction=d,strength=.3,mid_level=.25,vertex_group='half' if d=='X' else '')
o,m=md('disp_w','DISPLACE',direction='Y',space='GLOBAL',strength=.3); o.rotation_euler=(.4,.5,.6)
# cages
def cage(o,m,kind='KEY_BSPLINE',n=(3,2,4)):
    l=bpy.data.lattices.new('cage'); l.points_u,l.points_v,l.points_w=n
    l.interpolation_type_u=l.interpolation_type_v=l.interpolation_type_w=kind
    c=new('cage_'+o.name,l,near(o,(.1,0,.2)),(.1,.2,.3),(1.4,1,2)); m.object=c
    for i,p in enumerate(l.points): p.co_deform=Vector(p.co)+Vector((math.sin(i*1.3)*.2,math.cos(i*2.1)*.2,math.sin(i*.7)*.15))
for k in ('KEY_BSPLINE','KEY_LINEAR','KEY_CARDINAL','KEY_CATMULL_ROM'): md('lat_'+k,'LATTICE',setup=lambda o,m: cage(o,m,k))
md('lat_half','LATTICE',strength=.6,vertex_group='half',setup=lambda o,m: cage(o,m,n=(1,2,3)))
# along curves
def way(o,m,cyc=False,**k):
    c=bpy.data.curves.new('way','CURVE'); c.dimensions='3D'; s=c.splines.new('BEZIER'); P=[(0,0,0),(1,.6,.2),(2,.2,.8)]; s.bezier_points.add(2)
    for i,(p,x) in enumerate(zip(s.bezier_points,P)): p.co=x; p.handle_left_type=p.handle_right_type='AUTO'; p.radius=1+i*.4
    s.use_cyclic_u=cyc
    for a,v in k.items(): setattr(c,a,v)
    m.object=new('way_'+o.name,c,near(o,(.1,.1,0)),(0,.1,.2))
for ax in ('POS_X','POS_Z','NEG_X','NEG_Y'): md('cur_'+ax,'CURVE',deform_axis=ax,setup=way)
md('cur_b','CURVE',setup=lambda o,m: way(o,m,use_deform_bounds=True)); md('cur_s','CURVE',setup=lambda o,m: way(o,m,use_deform_bounds=True,use_stretch=True))
md('cur_r','CURVE',deform_axis='POS_Z',setup=lambda o,m: way(o,m,use_radius=False)); md('cur_c','CURVE',deform_axis='POS_Z',setup=lambda o,m: way(o,m,cyc=True))
# round a closed one
rr=bpy.data.curves.new('wayround','CURVE'); rr.dimensions='3D'; rr.use_path=True; s=rr.splines.new('BEZIER'); s.bezier_points.add(2); s.use_cyclic_u=True
for p,x in zip(s.bezier_points,[(0,0,0),(3,2,1),(6,0,0)]): p.co=x; p.handle_left_type=p.handle_right_type='AUTO'
rr=link(bpy.data.objects.new('wayround',rr)); rr.location=(0,-8,0)
for i,f in enumerate((0,.1,.55)):
    o=prim('primitive_cube_add','round%d'%i,red,(0,0,0),size=.3); k=o.constraints.new('FOLLOW_PATH'); k.target=rr; k.use_fixed_location=True; k.offset_factor=f; k.use_curve_follow=True; k.forward_axis='FORWARD_Y'; k.up_axis='UP_Z'
# onto another thing
bpy.ops.mesh.primitive_uv_sphere_add(segments=12,ring_count=8,radius=.45); ball=bpy.context.object.data; bpy.data.objects.remove(bpy.context.object)
def onto(o,m): m.target=new('ball_'+o.name,ball,near(o,(.1,0,.2)),(.2,.1,0),(1,1,1.3))
for w in ('ON_SURFACE','INSIDE','OUTSIDE','OUTSIDE_SURFACE','ABOVE_SURFACE'): md('shr_'+w,'SHRINKWRAP',wrap_mode=w,offset=.08,setup=onto)
md('shr_v','SHRINKWRAP',wrap_method='NEAREST_VERTEX',offset=.05,setup=onto,vertex_group='half')
md('shr_z','SHRINKWRAP',wrap_method='PROJECT',offset=.05,use_project_z=True,use_negative_direction=True,setup=onto); md('shr_n','SHRINKWRAP',wrap_method='PROJECT',offset=.02,use_negative_direction=True,project_limit=.5,setup=onto)
# hooks
def hang(o,m):
    e=new('hook_'+o.name,None,near(o,(.2,0,.5)),(.1,.2,.3)); m.object=e; bpy.context.view_layer.update()
    m.vertex_indices_set([v.index for v in o.data.vertices if v.co.z>0]); m.center=(.1,0,.6)
    m.matrix_inverse=e.matrix_world.inverted()@o.matrix_world
    e.location.x+=.5; e.rotation_euler.z+=.6
for f in ('NONE','SMOOTH','LINEAR','SHARP','ROOT','SPHERE','CONSTANT','INVERSE_SQUARE'): md('hook_'+f,'HOOK',falloff_type=f,falloff_radius=.8,strength=.9,setup=hang)
# as time goes on
W=dict(f='primitive_grid_add',k2=dict(x_subdivisions=9,y_subdivisions=9,size=3))
md('wave','WAVE',**W); md('wave1','WAVE',use_y=False,use_cyclic=False,speed=.1,height=.3,width=1,narrowness=2,time_offset=-12,start_position_x=.3,**W); md('waven','WAVE',use_normal=True,use_normal_x=False,falloff_radius=1.1,vertex_group='half',lifetime=10,damping_time=15,**W)
def keyed(o,m,path,a,b):
    setattr(m,path,a); m.keyframe_insert(path,frame=1); setattr(m,path,b); m.keyframe_insert(path,frame=18)
md('grows','SIMPLE_DEFORM',deform_method='BEND',deform_axis='Y',setup=lambda o,m: keyed(o,m,'angle',.1,1.5)); md('casts','CAST',setup=lambda o,m: keyed(o,m,'factor',0,.9))
def walks(o,m,f):
    f(o,m); h=m.object or m.target
    h.keyframe_insert('location',frame=3); h.location.x+=.6; h.location.z-=.3; h.keyframe_insert('location',frame=15)
md('hook_goes','HOOK',setup=lambda o,m: walks(o,m,hang)); md('lat_goes','LATTICE',setup=lambda o,m: walks(o,m,cage)); md('cur_goes','CURVE',setup=lambda o,m: walks(o,m,way))
o,m=md('goes','LATTICE',setup=cage); o.keyframe_insert('location',frame=1); o.location.y+=.7; o.keyframe_insert('location',frame=12); o.modifiers.new('s','SUBSURF').render_levels=1; o.modifiers['s'].levels=1
# only what belongs to a group
md('mask','MASK',vertex_group='half',threshold=.6); md('maski','MASK',vertex_group='half',threshold=.6,invert_vertex_group=True)
c=bpy.data.cameras.new('cam'); co=link(bpy.data.objects.new('cam',c)); co.location=(14,-30,14); co.rotation_euler=(1.2,0,0); sc.camera=co
bpy.ops.wm.save_as_mainfile(filepath=out,compress=True)
# what Blender itself makes of it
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
                x['pts']=[c for p in w for c in p]; x['mean']=[sum(p[k] for p in w)/len(w) for k in range(3)]
            ob.to_mesh_clear()
        r[n]=x
    return r
def short(x):
    if isinstance(x,float): return round(x,5)
    if isinstance(x,dict): return {k:short(v) for k,v in x.items()}
    return [short(v) for v in x] if isinstance(x,list) else x
json.dump(short({'fps':sc.render.fps/sc.render.fps_base,'first':sc.frame_start,'frames':{f:truth(f) for f in FRAMES}}),open(out+'.json','w'),separators=(',',':'))
