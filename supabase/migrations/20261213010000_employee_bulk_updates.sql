-- One reviewed change, one transaction. No contact, account or pay writes.
begin;
create table hris_private.employee_bulk_receipts (
    company_id uuid not null references public.companies(id),
    actor_id uuid not null,
    request_id uuid not null,
    submitted jsonb not null,
    saved_at timestamptz not null default clock_timestamp(),
    primary key (company_id, actor_id, request_id)
);
alter table hris_private.employee_bulk_receipts enable row level security;
revoke all on hris_private.employee_bulk_receipts from public, anon, authenticated;

create function hris_private.apply_employee_batch(p_batch jsonb) returns uuid
language plpgsql security definer set search_path='' as $$
declare
    actor uuid := (select auth.uid());
    company uuid := (p_batch->>'company_id')::uuid;
    request_id_ uuid := (p_batch->>'id')::uuid;
    field_name text := p_batch->>'field';
    new_value text := p_batch->>'value';
    reason_ text := p_batch->>'reason';
    ref uuid;
    item jsonb;
    saved jsonb;
    person public.employees;
    latest bigint;
    shift_day date;
begin
    if company is null or actor is null or p_batch->>'actor' is distinct from actor::text
        or not hris_private.has_staff_capability(company,'personnel') then
        raise exception 'Personnel access required.' using errcode='42501';
    end if;
    perform pg_advisory_xact_lock(hashtextextended(company::text,7));
    perform 1 from public.company_members m where m.company_id=company and m.user_id=actor and m.active for share;
    if not found or not hris_private.has_staff_capability(company,'personnel')
        or (field_name='shift' and not hris_private.has_staff_capability(company,'attendance_administration')) then
        raise exception 'Your access changed. Refresh before continuing.' using errcode='42501';
    end if;
    if jsonb_typeof(p_batch) is distinct from 'object' or octet_length(p_batch::text)>65536
        or p_batch-array['company_id','actor','id','field','value','reason','revision','effective_on','timezone','rows'] <> '{}'::jsonb
        or request_id_ is null or request_id_='00000000-0000-0000-0000-000000000000'
        or field_name is null or field_name not in ('department','job_title','reports_to','employment_type','work_location','shift')
        or jsonb_typeof(p_batch->'value') is distinct from 'string'
        or jsonb_typeof(p_batch->'reason') is distinct from 'string'
        or char_length(btrim(reason_)) not between 1 and 500 or reason_ ~ '[[:cntrl:]]'
        or new_value<>btrim(new_value) or new_value ~ '[[:cntrl:]]'
        or char_length(new_value) not between 1 and (case when field_name='job_title' then 100 else 80 end)
        or jsonb_typeof(p_batch->'rows') is distinct from 'array' then
        raise exception 'Invalid bulk update.' using errcode='23514';
    end if;
    if jsonb_array_length(p_batch->'rows') not between 1 and 100
        or (select count(distinct (v->>'id')::uuid) from jsonb_array_elements(p_batch->'rows') v) <> jsonb_array_length(p_batch->'rows') then
        raise exception 'Choose 1 to 100 distinct employees.' using errcode='23514';
    end if;
    select submitted into saved from hris_private.employee_bulk_receipts
        where company_id=company and actor_id=actor and request_id=request_id_;
    if found then
        if saved is distinct from p_batch then
            raise exception 'A different update already used this request.' using errcode='PT409';
        end if;
        return request_id_;
    end if;

    if field_name not in ('department','job_title') then
        ref:=new_value::uuid;
        if field_name='reports_to' then
            perform 1 from public.employees e where e.company_id=company and e.id=ref and e.status='active' for share;
            if not found or (select max(h.sequence) from public.employment_history h where h.company_id=company and h.employee_id=ref)
                is distinct from (p_batch->>'revision')::bigint then
                raise exception 'Supervisor changed. Refresh and review again.' using errcode='PT409';
            end if;
        elsif field_name='employment_type' then
            perform 1 from public.employment_types where company_id=company and id=ref and active and revision=(p_batch->>'revision')::bigint for share;
            if not found then raise exception 'Employment type changed. Refresh and review again.' using errcode='PT409'; end if;
        elsif field_name='work_location' then
            perform 1 from public.work_locations where company_id=company and id=ref and active and revision=(p_batch->>'revision')::bigint for share;
            if not found then raise exception 'Location changed. Refresh and review again.' using errcode='PT409'; end if;
        else
            shift_day:=(p_batch->>'effective_on')::date;
            if shift_day is null or shift_day::text is distinct from p_batch->>'effective_on' then
                raise exception 'Invalid shift date.' using errcode='23514';
            end if;
            perform 1 from public.shift_templates where company_id=company and id=ref and active and revision=(p_batch->>'revision')::bigint for share;
            if not found then raise exception 'Shift changed. Refresh and review again.' using errcode='PT409'; end if;
        end if;
    end if;

    for item in select value from jsonb_array_elements(p_batch->'rows') order by value->>'id' loop
        if jsonb_typeof(item) is distinct from 'object' or item-array['id','history','schedule'] <> '{}'::jsonb
            or jsonb_typeof(item->'history') is distinct from 'number' then
            raise exception 'Invalid employee preview.' using errcode='23514';
        end if;
        select * into person from public.employees e where e.id=(item->>'id')::uuid and e.company_id=company and e.status='active' for update;
        if not found then raise exception 'An employee is unavailable. Refresh and review again.' using errcode='PT409'; end if;
        select max(h.sequence) into latest from public.employment_history h where h.company_id=company and h.employee_id=person.id;
        if latest is null or latest is distinct from (item->>'history')::bigint then
            raise exception 'An employee changed. Refresh and review again.' using errcode='PT409';
        end if;
        if field_name='shift' then
            perform hris_private.assign_shift(jsonb_build_object(
                'employee_id',person.id,'template_id',ref,'expected_template_revision',p_batch->'revision',
                'expected_timezone',p_batch->'timezone','effective_on',shift_day,
                'expected_sequence',item->'schedule','reason',reason_));
        else
            update public.employees set
                department=case when field_name='department' then new_value else department end,
                job_title=case when field_name='job_title' then new_value else job_title end,
                reports_to=case when field_name='reports_to' then ref else reports_to end,
                employment_type_id=case when field_name='employment_type' then ref else employment_type_id end,
                work_location_id=case when field_name='work_location' then ref else work_location_id end
            where id=person.id and company_id=company;
        end if;
    end loop;
    insert into hris_private.employee_bulk_receipts(company_id,actor_id,request_id,submitted)
        values(company,actor,request_id_,p_batch);
    return request_id_;
end;$$;
revoke all on function hris_private.apply_employee_batch(jsonb) from public,anon,authenticated;
grant execute on function hris_private.apply_employee_batch(jsonb) to authenticated;
create function public.apply_employee_batch(p_batch jsonb) returns uuid
language sql security invoker set search_path='' as $$select hris_private.apply_employee_batch(p_batch)$$;
revoke all on function public.apply_employee_batch(jsonb) from public,anon,authenticated;
grant execute on function public.apply_employee_batch(jsonb) to authenticated;
commit;
