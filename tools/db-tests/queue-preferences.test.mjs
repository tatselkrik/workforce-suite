// Own-account preset storage against a fresh local PostgreSQL fixture.
import assert from 'node:assert/strict';
import {PGlite} from '@electric-sql/pglite';
import {btree_gist} from '@electric-sql/pglite/contrib/btree_gist';
import {replayWorkforceFixture} from './workforce-fixture.mjs';
const db=new PGlite({extensions:{btree_gist}});
let checks=0,n=1;
const id=()=>`97000000-0000-4000-8000-${String(n++).padStart(12,'0')}`;
const eq=(a,b,m)=>{assert.deepEqual(a,b,m);checks++;};
const deny=async(sql,args=[],codes=['42501','23514','PT409'])=>{
 try{await db.query(sql,args);}catch(e){assert(codes.includes(e.code),e.code+': '+e.message);checks++;return;}
 assert.fail('Expected denial');
};
try {
 await replayWorkforceFixture(db);
 const admin=id(),hr=id(),manager=id(),employee=id(),outsider=id();
 for(const u of [admin,hr,manager,employee,outsider])await db.query('insert into auth.users(id,email,email_confirmed_at)values($1,$2,now())',[u,`queue-${u}@example.invalid`]);
 const company=(await db.query("insert into public.companies(name,owner_id)values('Fictional queue preferences',$1)returning id",[admin])).rows[0].id;
 const session=async(u,role='authenticated')=>{await db.exec('reset role');await db.query("select set_config('request.jwt.claim.sub',$1,false)",[u??'']);await db.exec('set role '+role);};
 await session(admin);
 for(const [u,role]of[[hr,'hr_generalist'],[manager,'manager'],[employee,'employee']])await db.query('select public.save_company_account($1,$2,$3,true,null,null)',[u,`queue-${u}@example.invalid`,role]);
 const load=async(c=company)=>(await db.query('select public.get_queue_preferences($1)r',[c])).rows[0].r;
 const save=async(views,rev,rid=id(),c=company)=>(await db.query('select public.save_queue_preferences($1,$2,$3,$4::jsonb)r',[c,rev,rid,JSON.stringify(views)])).rows[0].r;
 const no=async(views,rev,rid=id(),c=company)=>deny('select public.save_queue_preferences($1,$2,$3,$4::jsonb)',[c,rev,rid,JSON.stringify(views)]);
 const filters={queue:'services',query:'',status:'overdue',assignee:'mine'};
 const view={id:id(),company_id:company,name:'My overdue requests',filters};
 const before=(await db.query('select public.my_hris_access()r')).rows[0].r;
 const empty=await load();eq(empty.views,[],'Empty collection');eq(empty.revision,0,'Initial revision');eq(empty.user_id,admin,'Own actor');
 const rid=id(),saved=await save([view],0,rid);eq(saved.revision,1,'One save');eq(saved.last_request_id,rid,'Exact request recorded');
 eq(await save([view],0,rid),saved,'Retry returns the same revision');
 await no([{...view,name:'Changed retry'}],0,rid);
 await no([],0);eq((await load()).views,[view],'Stale save cannot overwrite');
 const second={...view,id:id(),name:'Other queue',filters:{queue:'onboarding',query:'',status:'today',assignee:'mine'}};
 const two=await save([view,second],1);eq(two.revision,2,'Updated list');
 for(const user of[hr,manager]) {await session(user);eq((await load()).views,[],'Another user cannot read presets');const own=await save([view],0);eq(own.user_id,user,'Save binds server actor');}
 await session(admin);eq((await load()).views,[view,second],'Other accounts did not overwrite own list');
 await no([{...view,company_id:id()}],2);
 await no([view,{...view,id:id(),name:view.name.toUpperCase()}],2);
 await no([view,{...second,id:view.id}],2);
 await no(Array.from({length:21},(_,k)=>({...view,id:id(),name:'Queue '+k})),2);
 for(const bad of [null,{...filters,queue:'payroll'},{...filters,permission:'administrator'},{...filters,query:'x'.repeat(161)},
  {...filters,status:'unknown'},{queue:'leave',query:'',status:'all',from:'2026-02-30',through:null,period:'fixed'},
  {queue:'leave',query:'',status:'all',from:'2026-12-10',through:'2026-12-01',period:'fixed'},
  {queue:'attendance',query:'',status:'all',department:null,day:{basis:'today',date:'2026-12-10'}},
  {queue:'attendance',query:'',status:'all',department:null,day:{basis:'fixed',date:null}},
  {queue:'attendance',query:'',status:'all',department:null,day:{basis:null,date:null}},
  {queue:'leave',query:'',status:'all',from:null,through:null,period:null}]) {
  try {await no([{...view,filters:bad}],2);}catch(e){throw new Error('Invalid-filter case: '+JSON.stringify(bad),{cause:e});}
 }
 for(const queue of ['services','onboarding','leave','attendance']) {
  const f=queue==='services'?filters:queue==='onboarding'?second.filters:queue==='leave'?{queue,query:'',status:'needs_my_review',from:null,through:null,period:'last7'}:
   {queue,query:'',status:'missing',department:'',day:{basis:'yesterday',date:null}};
  for(const key of Object.keys(f)){const invalid={...f};delete invalid[key];await no([{...view,filters:invalid}],2);}
 }
 await session(manager);
 const four=[filters,second.filters,
  {queue:'leave',query:'',status:'needs_my_review',from:'2026-12-01',through:null,period:'fixed'},
  {queue:'attendance',query:'',status:'missing',department:'',day:{basis:'fixed',date:'2024-02-29'}}]
  .map((f,k)=>({...view,id:id(),name:'Saved queue '+k,filters:f}));
 eq((await save(four,1)).views,four,'All four queue formats and a real leap day round-trip');
 four[3].filters.day={basis:'yesterday',date:null};
 eq((await save(four,2)).views[3].filters.day,{basis:'yesterday',date:null},'Relative day is stored without a frozen date');
 await session(employee);await deny('select public.get_queue_preferences($1)',[company]);await no([],0);
 await db.exec('reset role');await db.query("update auth.users set raw_user_meta_data=$2::jsonb where id=$1",[employee,JSON.stringify({role:'administrator',staff_roles:['administrator']})]);
 await session(employee);await deny('select public.get_queue_preferences($1)',[company]);
 await session(outsider);await deny('select public.get_queue_preferences($1)',[company]);
 await session(null,'anon');await deny('select public.get_queue_preferences($1)',[company]);
 await session(admin);await deny('select * from hris_private.queue_preferences');
 eq((await db.query('select public.my_hris_access()r')).rows[0].r,before,'Preferences do not alter protected access');
 const removed=await save([],2);eq(removed.views,[],'Remove preferences only');eq(removed.revision,3,'Removal is revisioned');
 await db.exec('reset role');
 eq((await db.query("select relrowsecurity from pg_class where oid='hris_private.queue_preferences'::regclass")).rows[0].relrowsecurity,true,'Private table has RLS');
 eq((await db.query("select count(*)::int n from pg_proc p join pg_namespace n on n.oid=p.pronamespace where n.nspname='public' and p.prosecdef")).rows[0].n,0,'No exposed definer');
 await session(admin);await db.query('select public.save_company_account($1,$2,$3,false,null,null)',[hr,`queue-${hr}@example.invalid`,'hr_generalist']);
 await session(hr);await deny('select public.get_queue_preferences($1)',[company]);await no([],1);
 console.log(`Passed ${checks} own queue preference authorization, validation and retry assertions.`);
} finally {await db.close();}
