-- dupe relay storage. Holds ciphertext only; every row dies after 24h.
create schema if not exists dupe;
revoke all on schema dupe from public, anon, authenticated;

create table dupe.config (secret_sha256 text not null);
create table dupe.rooms (
  id text primary key,
  auth_sha256 text not null,
  last_seq bigint not null default 0,
  win_start timestamptz not null default now(),
  win_count int not null default 0,
  created_ip text not null,
  created_at timestamptz not null default now(),
  seen_at timestamptz not null default now()
);
create index rooms_ip on dupe.rooms (created_ip, created_at);
create table dupe.messages (
  room text not null references dupe.rooms(id) on delete cascade,
  seq bigint not null,
  sender text not null,
  body text not null,
  at timestamptz not null default now(),
  primary key (room, seq)
);
create index messages_at on dupe.messages (at);
alter table dupe.config enable row level security;
alter table dupe.rooms enable row level security;
alter table dupe.messages enable row level security;

-- Checks the relay secret (only the Vercel function has it), then the room's
-- auth token. The first device to show up claims the room.
create function dupe.open_room(p_secret text, p_room text, p_auth text, p_ip text)
returns void language plpgsql security definer set search_path = '' as $$
declare v_auth text;
begin
  if not exists (select 1 from dupe.config
    where secret_sha256 = encode(extensions.digest(p_secret, 'sha256'), 'hex')) then
    raise exception 'forbidden' using errcode = '42501';
  end if;
  select auth_sha256 into v_auth from dupe.rooms where id = p_room;
  if not found then
    if (select count(*) from dupe.rooms
        where created_ip = p_ip and created_at > now() - interval '1 hour') >= 20 then
      raise exception 'slow_down' using errcode = 'P0001';
    end if;
    insert into dupe.rooms (id, auth_sha256, created_ip)
      values (p_room, encode(extensions.digest(p_auth, 'sha256'), 'hex'), p_ip)
      on conflict do nothing;
    select auth_sha256 into v_auth from dupe.rooms where id = p_room;
  end if;
  if v_auth <> encode(extensions.digest(p_auth, 'sha256'), 'hex') then
    raise exception 'forbidden' using errcode = '42501';
  end if;
end $$;
revoke all on function dupe.open_room from public, anon, authenticated;

create function public.dupe_push(p_secret text, p_room text, p_auth text, p_ip text, p_sender text, p_body text)
returns bigint language plpgsql security definer set search_path = '' as $$
declare v_seq bigint; v_count int;
begin
  perform dupe.open_room(p_secret, p_room, p_auth, p_ip);
  -- Row lock makes seq gapless per room, so clients can spot a missed message.
  update dupe.rooms set
    last_seq = last_seq + 1,
    seen_at = now(),
    win_count = case when win_start < now() - interval '1 minute' then 1 else win_count + 1 end,
    win_start = case when win_start < now() - interval '1 minute' then now() else win_start end
  where id = p_room returning last_seq, win_count into v_seq, v_count;
  if v_count > 120 then
    raise exception 'slow_down' using errcode = 'P0001';
  end if;
  insert into dupe.messages (room, seq, sender, body) values (p_room, v_seq, p_sender, p_body);
  perform realtime.send(
    jsonb_build_object('seq', v_seq, 'from', p_sender, 'body', p_body),
    'm', 'dupe:' || p_room, false);
  return v_seq;
end $$;

-- p_after < 0 means "just tell me where the room is at".
create function public.dupe_pull(p_secret text, p_room text, p_auth text, p_ip text, p_after bigint)
returns jsonb language plpgsql security definer set search_path = '' as $$
declare v_last bigint; v_msgs jsonb := '[]';
begin
  perform dupe.open_room(p_secret, p_room, p_auth, p_ip);
  select last_seq into v_last from dupe.rooms where id = p_room;
  if p_after >= 0 then
    select coalesce(jsonb_agg(jsonb_build_object('seq', seq, 'from', sender, 'body', body) order by seq), '[]')
      into v_msgs from (
        select * from dupe.messages
        where room = p_room and seq > p_after and at > now() - interval '24 hours'
        order by seq limit 50) t;
  end if;
  return jsonb_build_object('last', v_last, 'messages', v_msgs);
end $$;

revoke all on function public.dupe_push, public.dupe_pull from public;
grant execute on function public.dupe_push, public.dupe_pull to anon;

select cron.schedule('dupe-sweep', '17 * * * *', $$
  delete from dupe.messages where at < now() - interval '24 hours';
  delete from dupe.rooms where seen_at < now() - interval '60 days';
$$);

-- Then, once, with the sha256 of your RELAY_SECRET:
--   insert into dupe.config values ('<hex sha256>');
