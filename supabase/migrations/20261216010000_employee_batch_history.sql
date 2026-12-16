-- Bind new receipts to the exact changes committed with them. Pre-existing
-- receipts have no verified post-write sequence and remain read-only.
begin;
create table hris_private.employee_batch_evidence(
    company_id uuid not null, actor_id uuid not null, request_id uuid not null,
    actor_name text not null, changes jsonb not null,
    primary key(company_id,actor_id,request_id),
    foreign key(company_id,actor_id,request_id)
        references hris_private.employee_bulk_receipts(company_id,actor_id,request_id)
);
create table hris_private.employee_batch_reversals(
    company_id uuid not null, actor_id uuid not null, request_id uuid not null,
    reversed_by uuid not null, reversed_name text not null, reason text not null,
    retry_id uuid not null, reversed_at timestamptz not null default clock_timestamp(),
    primary key(company_id,actor_id,request_id),
    unique(company_id,reversed_by,retry_id),
    foreign key(company_id,actor_id,request_id)
        references hris_private.employee_batch_evidence(company_id,actor_id,request_id)
);
alter table hris_private.employee_batch_evidence enable row level security;
alter table hris_private.employee_batch_reversals enable row level security;
revoke all on hris_private.employee_batch_evidence,hris_private.employee_batch_reversals from public,anon,authenticated;
create trigger keep_batch_evidence before update or delete on hris_private.employee_batch_evidence
    for each row execute function hris_private.employment_history_immutable();
create trigger keep_batch_reversals before update or delete on hris_private.employee_batch_reversals
    for each row execute function hris_private.employment_history_immutable();
create index employee_batch_timeline on hris_private.employee_bulk_receipts(company_id,saved_at desc,actor_id,request_id);

create function hris_private.batch_shift_label(plan jsonb) returns text
language sql immutable security invoker set search_path='' as $$
    select case when plan is null then 'Company calendar' else
        (plan->>'name') || ' · ' ||
        to_char(time '00:00'+make_interval(mins=>(plan->>'start_minute')::integer),'HH24:MI') || ' – ' ||
        to_char(time '00:00'+make_interval(mins=>(plan->>'end_minute')::integer),'HH24:MI') ||
        ' · v' || ((plan->>'template_revision')::bigint+1)::text end;
$$;
revoke all on function hris_private.batch_shift_label(jsonb) from public,anon,authenticated;

create function hris_private.capture_employee_batch() returns trigger
language plpgsql security definer set search_path='' as $$
declare
    item jsonb; emp uuid; event public.employment_history; shift_row public.shift_assignments;
    k text:=new.submitted->>'field'; prior jsonb; label_before text; label_after text;
    recs jsonb:='[]'; who text; day date;
begin
    select e.full_name into who from public.company_members m join public.employees e
      on e.company_id=m.company_id and e.id=m.employee_id where m.user_id=new.actor_id and m.company_id=new.company_id;
    for item in select value from jsonb_array_elements(new.submitted->'rows') loop
        emp:=(item->>'id')::uuid;
        select * into strict event from public.employment_history
          where company_id=new.company_id and employee_id=emp order by sequence desc limit 1;
        if k='shift' then
            day:=(new.submitted->>'effective_on')::date;
            select * into strict shift_row from public.shift_assignments
             where company_id=new.company_id and employee_id=emp and sequence=(item->>'schedule')::bigint+1
             and effective_on=day and actor_id=new.actor_id;
            select plan into prior from public.shift_assignments where company_id=new.company_id
             and employee_id=emp and sequence<shift_row.sequence and effective_on<=day
             order by effective_on desc,sequence desc limit 1;
            label_before:=hris_private.batch_shift_label(prior);
            label_after:=hris_private.batch_shift_label(shift_row.plan);
        else
            if event.sequence <= (item->>'history')::bigint or event.actor_id is distinct from new.actor_id
               or event.before_record is null then
                raise exception 'Every employee must have a recorded change.' using errcode='23514';
            end if;
            if k in ('work_location','employment_type','reports_to') then
                prior:=event.before_record->'employee'->(case when k='reports_to' then k else k||'_id' end);
                label_before:=event.before_record->>(k||'_name');
                label_after:=event.after_record->>(k||'_name');
            else
                prior:=event.before_record->'employee'->k;
                label_before:=event.before_record->'employee'->>k;
                label_after:=event.after_record->'employee'->>k;
            end if;
        end if;
        recs:=recs||jsonb_build_array(jsonb_build_object('id',emp,'history',event.sequence,
            'schedule',shift_row.sequence,'prior',prior,
            'person',concat(event.after_record#>>'{employee,full_name}',' · ',event.after_record#>>'{employee,employee_code}'),
            'before',coalesce(nullif(label_before,''),'Not set'),'after',coalesce(nullif(label_after,''),'Not set')));
    end loop;
    insert into hris_private.employee_batch_evidence values(new.company_id,new.actor_id,new.request_id,coalesce(who,'HR staff'),recs);
    return new;
end;$$;
revoke all on function hris_private.capture_employee_batch() from public,anon,authenticated;
create trigger capture_employee_batch after insert on hris_private.employee_bulk_receipts
    for each row execute function hris_private.capture_employee_batch();

create function hris_private.employee_batch_history(p_company uuid,p_page integer) returns jsonb
language plpgsql stable security definer set search_path='' as $$
declare result jsonb;
begin
    if p_page is null or p_page not between 0 and 1000000 or auth.uid() is null
       or not hris_private.has_staff_capability(p_company,'personnel') then
        raise exception 'Current personnel access required.' using errcode='42501';
    end if;
    select coalesce(jsonb_agg(to_jsonb(t) order by t.saved_at desc,t.actor_id,t.request_id),'[]') into result from (
        select r.company_id,r.actor_id,r.request_id,r.saved_at,r.submitted->>'field' as field,
            r.submitted->>'reason' as reason,case when r.submitted->>'field'='shift' then r.submitted->>'effective_on' end as effective_on,
            jsonb_array_length(r.submitted->'rows') as total,e.actor_name,e.changes,
            u.reversed_name,u.reversed_at,u.reason as reversal_reason
        from hris_private.employee_bulk_receipts r
        left join hris_private.employee_batch_evidence e using(company_id,actor_id,request_id)
        left join hris_private.employee_batch_reversals u using(company_id,actor_id,request_id)
        where r.company_id=p_company and (r.submitted->>'field'<>'shift'
            or hris_private.has_staff_capability(p_company,'attendance_administration'))
        order by r.saved_at desc,r.actor_id,r.request_id limit 11 offset p_page*10
    ) t;
    return result;
end;$$;

create function hris_private.reverse_employee_batch(p_undo jsonb) returns uuid
language plpgsql security definer set search_path='' as $$
declare
    c uuid:=(p_undo->>'company_id')::uuid; a uuid:=(p_undo->>'actor_id')::uuid;
    req uuid:=(p_undo->>'request_id')::uuid; retry uuid:=(p_undo->>'retry_id')::uuid;
    me uuid:=auth.uid(); note text:=btrim(p_undo->>'reason'); src jsonb; changes jsonb;
    u hris_private.employee_batch_reversals; row_ jsonb; emp uuid; k text; old_id uuid; old_text text;
    person public.employees; who text; prior jsonb;
begin
    if me is null or c is null or p_undo->>'user_id' is distinct from me::text
       or not hris_private.has_staff_capability(c,'personnel') then
        raise exception 'Current personnel access required.' using errcode='42501';
    end if;
    if retry is null or retry='00000000-0000-0000-0000-000000000000' or jsonb_typeof(p_undo->'reason') is distinct from 'string'
       or char_length(note) not between 1 and 500 or note ~ '[[:cntrl:]]'
       or p_undo-array['company_id','actor_id','request_id','user_id','retry_id','reason']<>'{}'::jsonb then
        raise exception 'Invalid reversal. Enter a short reason.' using errcode='23514';
    end if;
    perform pg_advisory_xact_lock(hashtextextended(c::text,7));
    select e.full_name into who from public.company_members m join public.employees e
      on e.id=m.employee_id and e.company_id=m.company_id where m.company_id=c and m.user_id=me and m.active for share of m;
    if not found or not hris_private.has_staff_capability(c,'personnel') then
        raise exception 'Personnel access changed.' using errcode='42501';
    end if;
    select r.submitted,b.changes into src,changes from hris_private.employee_bulk_receipts r
        join hris_private.employee_batch_evidence b using(company_id,actor_id,request_id)
        where r.company_id=c and r.actor_id=a and r.request_id=req;
    k:=src->>'field';
    if not found or (k='shift' and not hris_private.has_staff_capability(c,'attendance_administration')) then
        raise exception 'This batch is unavailable for reversal.' using errcode='42501';
    end if;
    select * into u from hris_private.employee_batch_reversals where company_id=c and actor_id=a and request_id=req;
    if found then
        if u.retry_id=retry and u.reversed_by=me and u.reason=note then return retry;end if;
        raise exception 'Already reversed. Reload batch history.' using errcode='PT409';
    end if;
    for row_ in select value from jsonb_array_elements(changes) order by value->>'id' loop
        emp:=(row_->>'id')::uuid;
        select * into person from public.employees where id=emp and company_id=c and status='active' for update;
        if not found or (select max(sequence) from public.employment_history where company_id=c and employee_id=emp)
            is distinct from (row_->>'history')::bigint then
            raise exception 'Employment changed since this batch. No records were restored.' using errcode='PT409';
        end if;
        old_text:=row_->>'prior';
        if k='shift' then
            prior:=row_->'prior';
            perform hris_private.assign_shift(jsonb_build_object('employee_id',emp,'template_id',prior->'template_id',
                'expected_template_revision',prior->'template_revision','expected_timezone',src->'timezone',
                'effective_on',src->'effective_on','expected_sequence',row_->'schedule','reason',note));
            if hris_private.shift_plan_at(c,emp,(src->>'effective_on')::date) is distinct from nullif(prior,'null'::jsonb) then
                raise exception 'The previous shift is no longer available unchanged.' using errcode='PT409';
            end if;
        else
            if k in ('reports_to','employment_type','work_location') then old_id:=old_text::uuid;end if;
            if old_id is not null then
                if k='reports_to' then
                    perform 1 from public.employees where company_id=c and id=old_id and status='active' and full_name=row_->>'before' for share;
                elsif k='employment_type' then
                    perform 1 from public.employment_types where company_id=c and id=old_id and active and name=row_->>'before' for share;
                else
                    perform 1 from public.work_locations where company_id=c and id=old_id and active and name=row_->>'before' for share;
                end if;
                if not found then raise exception 'A previous choice is no longer available unchanged.' using errcode='PT409';end if;
            end if;
            update public.employees set
                department=case when k='department' then old_text else department end,
                job_title=case when k='job_title' then old_text else job_title end,
                reports_to=case when k='reports_to' then old_id else reports_to end,
                employment_type_id=case when k='employment_type' then old_id else employment_type_id end,
                work_location_id=case when k='work_location' then old_id else work_location_id end
            where company_id=c and id=emp;
        end if;
    end loop;
    insert into hris_private.employee_batch_reversals values(c,a,req,me,who,note,retry,clock_timestamp());
    return retry;
end;$$;

create function public.employee_batch_history(p_company uuid,p_page integer) returns jsonb
language sql stable security invoker set search_path='' as $$ select hris_private.employee_batch_history(p_company,p_page) $$;
create function public.reverse_employee_batch(p_undo jsonb) returns uuid
language sql security invoker set search_path='' as $$ select hris_private.reverse_employee_batch(p_undo) $$;
revoke all on function public.employee_batch_history(uuid,integer),public.reverse_employee_batch(jsonb),
 hris_private.employee_batch_history(uuid,integer),hris_private.reverse_employee_batch(jsonb) from public,anon,authenticated;
grant execute on function public.employee_batch_history(uuid,integer),public.reverse_employee_batch(jsonb),
 hris_private.employee_batch_history(uuid,integer),hris_private.reverse_employee_batch(jsonb) to authenticated;
commit;
