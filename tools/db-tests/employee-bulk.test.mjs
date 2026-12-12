// Atomic staff bulk changes against a fresh local PostgreSQL fixture.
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
 for(const u of [admin,hr,manager,employee,outsider])await db.query('insert into auth.users(id,email,email_confirmed_at)values($1,$2,now())',[u,`bulk-${u}@example.invalid`]);
 const company=(await db.query("insert into public.companies(name,owner_id)values('Fictional bulk updates',$1)returning id",[admin])).rows[0].id;
 const session=async(u,role='authenticated')=>{await db.exec('reset role');await db.query("select set_config('request.jwt.claim.sub',$1,false)",[u??'']);await db.exec('set role '+role);};
 await session(admin);
 for(const [u,role]of[[hr,'hr_generalist'],[manager,'manager'],[employee,'employee']])await db.query('select public.save_company_account($1,$2,$3,true,null,null)',[u,`bulk-${u}@example.invalid`,role]);

 const call='select public.apply_employee_batch($1::jsonb) as result';
 const apply=async b=>(await db.query(call,[JSON.stringify(b)])).rows[0].result;
 const reject=async b=>deny(call,[JSON.stringify(b)]);
 const people=async()=>(await db.query(`select e.id,e.department,e.job_title,e.reports_to,e.employment_type_id,e.work_location_id,
   (select max(h.sequence)::int from public.employment_history h where h.employee_id=e.id) as history
   from public.employees e order by e.id`)).rows;
 const rows=async()=>(await people()).slice(0,2).map(({id,history})=>({id,history}));
 const batch=async(field='department',value='Operations')=>({company_id:company,actor:admin,id:id(),field,value,reason:'Team transfer',rows:await rows()});
 const b=await batch(), original=await people();
 eq(b.rows.length,2);
 await reject({...b,rows:[]});
 await reject({...b,rows:Array.from({length:101},()=>({id:id(),history:1}))});
 await reject({...b,rows:[b.rows[0],b.rows[0]]});
 await reject({...b,field:'annual_leave_days'});
 await reject({...b,actor:hr});
 await reject({...b,reason:''});
 await reject({...b,company_id:id()});
 await reject({...b,rows:[b.rows[0],{...b.rows[1],history:0}]});
 eq(await people(),original,'A stale later row rolls back the first update');
 for(const actor of [manager,employee,outsider]){
   await session(actor);
   await reject({...b,actor});
 }
 await session(null,'anon');await reject(b);
 await session(admin);
 eq(await apply(b),b.id);
 const saved=await people();
 eq(saved.slice(0,2).map(p=>p.department),['Operations','Operations']);
 eq(saved.slice(2),original.slice(2));
 eq(await apply(b),b.id);
 eq(await people(),saved,'Retry cannot duplicate history');
 await reject({...b,value:'Changed'});
 await reject({...b,id:id()});
 const supervisor=saved[2];
 const mgr={...await batch('reports_to',supervisor.id),revision:supervisor.history};
 await apply(mgr);
 eq((await people()).slice(0,2).map(p=>p.reports_to),[supervisor.id,supervisor.id]);
 const current=await people();
 await reject({...await batch('reports_to',current[0].id),revision:current[0].history,rows:[{id:supervisor.id,history:supervisor.history}]});
 for(const field of ['work_location','employment_type']){
   const ref=(await db.query('select id,revision::int from public.'+field+'s where active limit 1')).rows[0];
   const change={...await batch(field,ref.id),revision:ref.revision};
   await reject({...change,revision:999});
   await apply(change);
   eq((await people()).slice(0,2).map(p=>p[field+'_id']),[ref.id,ref.id]);
 }
 const template=(await db.query('select public.save_shift_template($1::jsonb)id',[JSON.stringify({name:'Day',days:[1,2,3,4,5],start_minute:480,end_minute:1020,works_on_holidays:false,active:true,id:null,expected_revision:null,break_rules:[]})])).rows[0].id;
 const timezone=(await db.query('select timezone from public.companies')).rows[0].timezone;
 const shift={...await batch('shift',template),revision:0,effective_on:'2030-01-01',timezone};
 shift.rows.forEach(r=>r.schedule=0);
 const shifts=async()=>(await db.query('select count(*)::int as n from public.shift_assignments')).rows[0].n;
 await reject({...shift,rows:[shift.rows[0],{...shift.rows[1],schedule:9}]});
 eq(await shifts(),0);
 eq(await apply(shift),shift.id);eq(await apply(shift),shift.id);
 eq(await shifts(),2);
 await reject({...shift,id:id()});
 const updated={...await batch('job_title','Specialist'),actor:hr};
 await session(hr);eq(await apply(updated),updated.id);
 await deny('select * from hris_private.employee_bulk_receipts');
 await session(admin);eq((await people())[0].job_title,'Specialist');
 await db.query("select public.save_company_account($1,$2,'manager',true,null,null)",[hr,`bulk-${hr}@example.invalid`]);
 await session(hr);await reject(updated);
 console.log(checks+' employee bulk checks passed');
}finally{await db.close();}
