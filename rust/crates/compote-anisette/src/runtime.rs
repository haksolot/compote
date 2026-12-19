//! Apple's ADI, run across four isolated guest machines: the `commerce` client, the
//! `adid` daemon, the `fairplayd` daemon and the FairPlayIOKit kernel extension.

use std::rc::Rc;
use std::sync::Arc;

use crate::error::{Error, Result, guest_add, require};
use crate::machine::{Machine, weak};
use crate::profile::{Entries, Profile};
use crate::services::STATE_PATH;

pub(crate) struct AdiRuntime {
    client: Rc<Machine>,
    daemon: Rc<Machine>,
    fairplay: Rc<Machine>,
    kernel: Rc<Machine>,
    entries: Entries,
    daemon_handler: u64,
}

fn check_status(status: u64, not_provisioned_hint: &str) -> Result<()> {
    let code = status as i32;
    if code == 0 {
        return Ok(());
    }
    let hint = if code == Error::NOT_PROVISIONED {
        not_provisioned_hint
    } else {
        ""
    };
    Err(Error::adi(
        format!("Apple ADI returned error {code}{hint}"),
        code,
    ))
}

impl AdiRuntime {
    pub fn new(identifier: [u8; 16], state: &[u8], profile: &Arc<Profile>) -> Result<Self> {
        let client = Machine::new("commerce", profile, false)?;
        let daemon = Machine::new("adid", profile, true)?;
        let fairplay = Machine::new("fairplayd", profile, true)?;
        let kernel = Machine::new("FairPlayIOKit", profile, false)?;
        for machine in [&client, &daemon, &fairplay, &kernel] {
            machine.services.borrow_mut().host_uuid = identifier;
        }
        if !state.is_empty() {
            daemon
                .services
                .borrow_mut()
                .files
                .insert(STATE_PATH.to_string(), state.to_vec());
        }
        let entries = profile.entries.clone();

        let fairplay_weak = weak(&fairplay);
        kernel.callouts.borrow_mut().mach_rpc = Some(Box::new(move |request, capacity| {
            let fairplay = fairplay_weak
                .upgrade()
                .ok_or_else(|| Error::new("ADI session is closed"))?;
            mach_rpc(&fairplay, request, capacity)
        }));
        let kernel_context = initialize_kernel(&kernel, &entries)?;
        for machine in [&fairplay, &daemon, &client] {
            let kernel_weak = weak(&kernel);
            let kernel_entries = entries.clone();
            machine.callouts.borrow_mut().fair_play = Some(Box::new(move |indirect| {
                let kernel = kernel_weak
                    .upgrade()
                    .ok_or_else(|| Error::new("ADI session is closed"))?;
                fair_play(&kernel, &kernel_entries, kernel_context, indirect)
            }));
            if Rc::ptr_eq(machine, &fairplay) {
                fairplay.invoke(entries.fair_play_daemon_main, &[0, 0, 0])?;
            }
        }
        // adid's main parks in its run loop once it has installed its XPC listener.
        let _ = daemon.invoke(entries.daemon_main, &[0, 0, 0, 0]);
        let listener = daemon.services.borrow().xpc_event_handler;
        require(listener != 0, "ADI daemon did not install a listener")?;
        let connection = daemon.services.borrow_mut().new_xpc_object(None);
        invoke_block(&daemon, listener, connection)?;
        let daemon_handler = daemon.services.borrow().xpc_event_handler;
        require(
            daemon_handler != listener && daemon_handler != 0,
            "ADI daemon did not install a request handler",
        )?;
        Ok(Self {
            client,
            daemon,
            fairplay,
            kernel,
            entries,
            daemon_handler,
        })
    }

    /// Calls a commerce ADI function; a request it sends over XPC is answered by
    /// running adid, then the call is replayed with the reply available.
    fn invoke(&self, address: u64, arguments: &[u64]) -> Result<u64> {
        {
            let mut services = self.client.services.borrow_mut();
            services.xpc_data.clear();
            services.xpc_sync_reply = None;
        }
        let first = self.client.invoke(address, arguments);
        let request = std::mem::take(&mut self.client.services.borrow_mut().xpc_data);
        if request.is_empty() {
            return first;
        }
        let object = {
            let mut services = self.daemon.services.borrow_mut();
            services.xpc_reply.clear();
            services.xpc_replied = false;
            services.new_xpc_object(Some(request))
        };
        let outcome = invoke_block(&self.daemon, self.daemon_handler, object);
        let _ = self.daemon.services.borrow_mut().release_xpc_object(object);
        outcome?;
        let reply = {
            let services = self.daemon.services.borrow();
            require(
                services.xpc_replied && !services.xpc_reply.is_empty(),
                "ADI daemon returned no reply",
            )?;
            services.xpc_reply.clone()
        };
        self.client.services.borrow_mut().xpc_sync_reply = Some(reply);
        self.client.invoke(address, arguments)
    }

    pub fn start_provisioning(&self, challenge: &[u8]) -> Result<(u32, Vec<u8>)> {
        require(
            !challenge.is_empty() && challenge.len() <= 1 << 20,
            "Invalid provisioning challenge",
        )?;
        let result = (|| {
            let input = self.client.scratch(challenge, None)?;
            let pointer = self.client.scratch(&[], Some(8))?;
            let length = self.client.scratch(&[], Some(4))?;
            let session = self.client.scratch(&[], Some(4))?;
            check_status(
                self.invoke(
                    self.entries.start_provisioning,
                    &[
                        u64::MAX - 1,
                        input,
                        challenge.len() as u64,
                        pointer,
                        length,
                        session,
                    ],
                )?,
                "",
            )?;
            Ok((
                self.client.engine.read_u32(session)?,
                self.read_output(pointer, length)?,
            ))
        })();
        self.client.clear_scratch();
        result
    }

    pub fn end_provisioning(&self, session: u32, ptm: &[u8], tk: &[u8]) -> Result<Vec<u8>> {
        require(
            !ptm.is_empty() && ptm.len() <= 1 << 20 && !tk.is_empty() && tk.len() <= 1 << 20,
            "Invalid provisioning completion",
        )?;
        let result = (|| {
            let metadata = self.client.scratch(ptm, None)?;
            let key = self.client.scratch(tk, None)?;
            check_status(
                self.invoke(
                    self.entries.end_provisioning,
                    &[
                        u64::from(session),
                        metadata,
                        ptm.len() as u64,
                        key,
                        tk.len() as u64,
                    ],
                )?,
                "",
            )?;
            self.state()
        })();
        self.client.clear_scratch();
        result
    }

    /// The machine ID, the one-time password and the updated provisioning state.
    pub fn request_otp(&self) -> Result<(Vec<u8>, Vec<u8>, Vec<u8>)> {
        let result = (|| {
            let mid = self.client.scratch(&[], Some(8))?;
            let mid_length = self.client.scratch(&[], Some(4))?;
            let otp = self.client.scratch(&[], Some(8))?;
            let otp_length = self.client.scratch(&[], Some(4))?;
            check_status(
                self.invoke(
                    self.entries.request_otp,
                    &[u64::MAX - 1, mid, mid_length, otp, otp_length],
                )?,
                ": this identity is not provisioned; provision it, then request the OTP again",
            )?;
            Ok((
                self.read_output(mid, mid_length)?,
                self.read_output(otp, otp_length)?,
                self.state()?,
            ))
        })();
        self.client.clear_scratch();
        result
    }

    fn read_output(&self, pointer: u64, length: u64) -> Result<Vec<u8>> {
        let address = self.client.engine.read_u64(pointer)?;
        let count = self.client.engine.read_u32(length)?;
        require(
            count > 0 && count <= 16 << 20 && address != 0,
            "Invalid ADI output buffer",
        )?;
        self.client.engine.read(address, u64::from(count))
    }

    fn state(&self) -> Result<Vec<u8>> {
        match self.daemon.services.borrow().files.get(STATE_PATH) {
            Some(data) if !data.is_empty() => Ok(data.clone()),
            _ => Err(Error::new("ADI state was not created")),
        }
    }
}

impl Drop for AdiRuntime {
    fn drop(&mut self) {
        // The callouts reference other machines weakly; drop them first all the same.
        for machine in [&self.client, &self.daemon, &self.fairplay, &self.kernel] {
            let mut callouts = machine.callouts.borrow_mut();
            callouts.fair_play = None;
            callouts.mach_rpc = None;
        }
    }
}

fn initialize_kernel(kernel: &Machine, entries: &Entries) -> Result<u64> {
    let result = (|| {
        kernel.invoke(entries.kernel_start, &[])?;
        check_status(kernel.invoke(entries.kernel_setup, &[])?, "")?;
        let output = kernel.scratch(&[], Some(8))?;
        let task = kernel.services.borrow_mut().allocate(4096, 16)?;
        kernel.engine.write(task, &[0; 4096])?;
        check_status(
            kernel.invoke(entries.kernel_init, &[0, output, 0, task])?,
            "",
        )?;
        let context = kernel.engine.read_u64(output)?;
        require(context != 0, "FairPlay kernel returned no session context")?;
        Ok(context)
    })();
    kernel.clear_scratch();
    result
}

fn fair_play(
    kernel: &Machine,
    entries: &Entries,
    context: u64,
    indirect: &[u8],
) -> Result<(Vec<u8>, i32)> {
    let probe = kernel.engine.read_u64(entries.kernel_stack_probe)?;
    require(
        probe == entries.kernel_stack_probe_value,
        "Unexpected FairPlay kernel stack probe",
    )?;
    let result = (|| {
        let address = kernel.scratch(indirect, None)?;
        let status = kernel.invoke(
            entries.kernel_message,
            &[address, indirect.len() as u64, context],
        )?;
        let updated = kernel.engine.read(address, indirect.len() as u64)?;
        Ok((updated, status as i32))
    })();
    kernel.clear_scratch();
    result
}

fn mach_rpc(fairplay: &Machine, request: &[u8], capacity: usize) -> Result<Vec<u8>> {
    let (callback, info) = {
        let services = fairplay.services.borrow();
        (services.mach_port_callback, services.mach_port_info)
    };
    require(callback != 0, "FairPlay daemon has no Mach callback")?;
    let result = (|| {
        let address = fairplay.scratch(request, Some(request.len().max(capacity) as u64))?;
        fairplay.services.borrow_mut().mach_message_reply.clear();
        fairplay.invoke(callback, &[u64::MAX, address, request.len() as u64, info])?;
        let reply = std::mem::take(&mut fairplay.services.borrow_mut().mach_message_reply);
        require(!reply.is_empty(), "FairPlay daemon returned no Mach reply")?;
        Ok(reply)
    })();
    fairplay.clear_scratch();
    result
}

fn invoke_block(machine: &Machine, block: u64, argument: u64) -> Result<()> {
    let handler = machine.engine.read_u64(guest_add(block, 16)?)?;
    machine.invoke(handler, &[block, argument])?;
    Ok(())
}
