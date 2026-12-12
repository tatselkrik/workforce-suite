-- Own-account display filters. These values convey no record permission.
begin;
create function hris_private.queue_filter_date(v jsonb) returns boolean
language plpgsql immutable set search_path='' as $$
begin
 if v='null'::jsonb then return true;end if;
 if jsonb_typeof(v) is distinct from 'string' or (v#>>'{}') !~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}$' then return false;end if;
 return to_char((v#>>'{}')::date,'YYYY-MM-DD')=(v#>>'{}');
exception when datetime_field_overflow or invalid_datetime_format then return false;
end;$$;
revoke all on function hris_private.queue_filter_date(jsonb) from public,anon,authenticated;

create function hris_private.valid_queue_views(cid uuid,vs jsonb) returns boolean
language plpgsql immutable set search_path='' as $$
declare v jsonb;f jsonb;q text;
begin
 if cid is null or vs is null or jsonb_typeof(vs)<>'array' then return false;end if;
 if jsonb_array_length(vs)>20 or octet_length(vs::text)>65536 then return false;end if;
 for v in select value from jsonb_array_elements(vs) loop
  if jsonb_typeof(v)<>'object' or v-array['id','company_id','name','filters']<>'{}'::jsonb
   or v->>'company_id' is distinct from cid::text
   or coalesce(v->>'id','') !~ '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'
   or v->>'id'='00000000-0000-0000-0000-000000000000'
   or jsonb_typeof(v->'name') is distinct from 'string' or char_length(v->>'name') not between 1 and 80
   or v->>'name'<>btrim(v->>'name') or v->>'name'~'[[:cntrl:]]'
   or jsonb_typeof(v->'filters') is distinct from 'object' then return false;end if;
  f:=v->'filters';q:=f->>'queue';
  if jsonb_typeof(f->'query') is distinct from 'string' or char_length(f->>'query')>160
   or f->>'query'~'[[:cntrl:]]' or jsonb_typeof(f->'status') is distinct from 'string' then return false;end if;
  if q='attendance' then
   if not(f?&array['queue','query','department','status','day']) or f-array['queue','query','department','status','day']<>'{}'::jsonb
    or f->>'status' not in('all','open','completed','missing','on_leave')
    or not(f->'department'='null'::jsonb or (jsonb_typeof(f->'department')='string' and char_length(f->>'department')<=80 and f->>'department'!~'[[:cntrl:]]'))
    or jsonb_typeof(f->'day') is distinct from 'object' then return false;end if;
   if not((f->'day')?&array['basis','date']) or (f->'day')-array['basis','date']<>'{}'::jsonb
    or jsonb_typeof(f->'day'->'basis') is distinct from 'string' or (f->'day'->>'basis') not in('today','yesterday','fixed')
    or not hris_private.queue_filter_date(f->'day'->'date')
    or ((f->'day'->>'basis')='fixed') is distinct from ((f->'day'->'date')<>'null'::jsonb) then return false;end if;
  elsif q='leave' then
   if not(f?&array['queue','query','status','from','through','period']) or f-array['queue','query','status','from','through','period']<>'{}'::jsonb
    or f->>'status' not in('all','needs_my_review','pending','approved','rejected','cancelled')
    or jsonb_typeof(f->'period') is distinct from 'string' or (f->>'period') not in('fixed','last7','last30','this_month')
    or not hris_private.queue_filter_date(f->'from') or not hris_private.queue_filter_date(f->'through')
    or (f->>'from' is not null and f->>'through' is not null and f->>'from'>f->>'through') then return false;end if;
  elsif q in('onboarding','services') then
   if not(f?&array['queue','query','status','assignee']) or f-array['queue','query','status','assignee']<>'{}'::jsonb
    or jsonb_typeof(f->'assignee') is distinct from 'string'
    or (f->>'assignee') not in('any','mine','unassigned') then return false;end if;
   if q='onboarding' and f->>'status' not in('open','overdue','today','all') then return false;end if;
   if q='services' and f->>'status' not in('all','active','overdue','today','submitted','in_progress','waiting_on_employee','completed','cancelled') then return false;end if;
  else return false;end if;
 end loop;
 return(select count(*)=count(distinct e->>'id') and count(*)=count(distinct(e->'filters'->>'queue',lower(e->>'name')))from jsonb_array_elements(vs)e);
end;$$;
revoke all on function hris_private.valid_queue_views(uuid,jsonb) from public,anon,authenticated;

create table hris_private.queue_preferences(
 user_id uuid not null references auth.users(id)on delete cascade,
 company_id uuid not null references public.companies(id)on delete cascade,
 views jsonb not null default '[]'::jsonb,
 revision bigint not null default 0 check(revision>=0),
 last_request_id uuid,
 updated_at timestamptz not null default clock_timestamp(),
 primary key(user_id,company_id),
 constraint queue_preferences_views check(hris_private.valid_queue_views(company_id,views)),
 constraint queue_preferences_request check(last_request_id is null or last_request_id<>'00000000-0000-0000-0000-000000000000'::uuid)
);
create index queue_preferences_company_idx on hris_private.queue_preferences(company_id);
alter table hris_private.queue_preferences enable row level security;
revoke all on hris_private.queue_preferences from public,anon,authenticated;
grant all on hris_private.queue_preferences to service_role;

create function hris_private.get_queue_preferences(p_company_id uuid)returns jsonb
language plpgsql security definer set search_path='' as $$
declare subject uuid:=(select auth.uid());r hris_private.queue_preferences;
begin
 perform 1 from public.company_members m where m.company_id=p_company_id and m.user_id=subject and m.active for share;
 if not found or subject is null or not hris_private.has_staff_capability(p_company_id,'desktop')then
  raise exception 'Current desktop staff access is required.'using errcode='42501';end if;
 select * into r from hris_private.queue_preferences where user_id=subject and company_id=p_company_id;
 return jsonb_build_object('schema_version',1,'company_id',p_company_id,'user_id',subject,
  'revision',coalesce(r.revision,0),'last_request_id',r.last_request_id,'views',coalesce(r.views,'[]'::jsonb));
end;$$;
revoke all on function hris_private.get_queue_preferences(uuid)from public,anon,authenticated;
grant execute on function hris_private.get_queue_preferences(uuid)to authenticated;
create function public.get_queue_preferences(p_company_id uuid)returns jsonb
language sql security invoker set search_path='' as $$select hris_private.get_queue_preferences(p_company_id);$$;
revoke all on function public.get_queue_preferences(uuid)from public,anon,authenticated;
grant execute on function public.get_queue_preferences(uuid)to authenticated;

create function hris_private.save_queue_preferences(p_company_id uuid,p_expected_revision bigint,p_request_id uuid,p_views jsonb)returns jsonb
language plpgsql security definer set search_path='' as $$
declare subject uuid:=(select auth.uid());r hris_private.queue_preferences;
begin
 perform 1 from public.company_members m where m.company_id=p_company_id and m.user_id=subject and m.active for share;
 if not found or subject is null or not hris_private.has_staff_capability(p_company_id,'desktop')then
  raise exception 'Current desktop staff access is required.'using errcode='42501';end if;
 if p_expected_revision is null or p_expected_revision<0 or p_expected_revision=9223372036854775807
  or p_request_id is null or p_request_id='00000000-0000-0000-0000-000000000000'::uuid
  or not hris_private.valid_queue_views(p_company_id,p_views)then
  raise exception 'Saved queue filters are invalid or exceed their limits.'using errcode='23514';end if;
 insert into hris_private.queue_preferences(user_id,company_id)values(subject,p_company_id)on conflict(user_id,company_id)do nothing;
 select * into r from hris_private.queue_preferences where user_id=subject and company_id=p_company_id for update;
 if r.last_request_id=p_request_id then
  if r.views<>p_views or r.revision<>p_expected_revision+1 then raise exception 'This save identity was used for a different change.'using errcode='23514';end if;
 else
  if r.revision<>p_expected_revision then raise exception 'Saved filters changed in another session. Reload and review before saving.'using errcode='PT409';end if;
  update hris_private.queue_preferences set views=p_views,revision=revision+1,last_request_id=p_request_id,updated_at=clock_timestamp()
   where user_id=subject and company_id=p_company_id returning * into r;
 end if;
 return jsonb_build_object('schema_version',1,'company_id',r.company_id,'user_id',r.user_id,'revision',r.revision,'last_request_id',r.last_request_id,'views',r.views);
end;$$;
revoke all on function hris_private.save_queue_preferences(uuid,bigint,uuid,jsonb)from public,anon,authenticated;
grant execute on function hris_private.save_queue_preferences(uuid,bigint,uuid,jsonb)to authenticated;
create function public.save_queue_preferences(p_company_id uuid,p_expected_revision bigint,p_request_id uuid,p_views jsonb)returns jsonb
language sql security invoker set search_path='' as $$select hris_private.save_queue_preferences(p_company_id,p_expected_revision,p_request_id,p_views);$$;
revoke all on function public.save_queue_preferences(uuid,bigint,uuid,jsonb)from public,anon,authenticated;
grant execute on function public.save_queue_preferences(uuid,bigint,uuid,jsonb)to authenticated;
commit;
