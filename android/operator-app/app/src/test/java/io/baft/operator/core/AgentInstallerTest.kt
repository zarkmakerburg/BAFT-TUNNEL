package io.baft.operator.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AgentInstallerTest {

    @Test
    fun theInstallCommandIsTheSignedInstallerWithACheckedName() {
        val command = AgentInstaller.installCommand("t1")
        assertTrue(command.contains(InstallGuide.INSTALLER_URL))
        assertTrue(command.contains("--register t1"))
        assertTrue(command.contains("--agent-listen 127.0.0.1:18080"))
        assertFalse("an install must never be started in the background", command.contains("&"))
    }

    @Test(expected = IllegalArgumentException::class)
    fun aNameWithAShellMetacharacterIsRefused() {
        AgentInstaller.installCommand("t1; rm -rf /")
    }

    @Test(expected = IllegalArgumentException::class)
    fun aNameWithASpaceOrRedirectIsRefused() {
        AgentInstaller.installCommand("t1 && reboot")
    }

    @Test
    fun theProbeOnlyReadsState() {
        val command = AgentInstaller.probeCommand("t1")
        assertTrue(command.startsWith("id -u;"))
        assertTrue(command.contains("systemctl is-active 'baft-tunnel-agent@t1.service'"))
        assertTrue(command.contains("systemctl show -p LoadState --value 'baft-tunnel-agent@t1.service'"))
        assertTrue(command.contains("test -s '/var/lib/baft-tunnel-agent/token'"))
        listOf("rm ", "systemctl stop", "systemctl start", "install.sh", "curl").forEach {
            assertFalse("the probe must not change the server: $it", command.contains(it))
        }
    }

    @Test
    fun theTokenIsReadFromTheRootOnlyFile() {
        assertEquals("cat /var/lib/baft-tunnel-agent/token", AgentInstaller.readTokenCommand())
    }

    @Test
    fun aProbeOfAnInstalledAndActiveAgentIsRunning() {
        val probe = AgentInstaller.parseProbe(
            "0\nactive\nloaded\nbaft-token=present\nbaft-tunnel 0.6.1\n",
        )
        assertEquals("loaded", probe.loadState)
        assertEquals(0, probe.uid)
        assertTrue(probe.isRoot)
        assertEquals("active", probe.activeState)
        assertTrue(probe.tokenPresent)
        assertEquals("baft-tunnel 0.6.1", probe.version)
        assertEquals(AgentPresence.RUNNING, probe.presence)
    }

    @Test
    fun aProbeOfAStoppedUnitIsInstalledButStopped() {
        val probe = AgentInstaller.parseProbe("0\nfailed\nloaded\nbaft-token=absent\n")
        assertEquals("failed", probe.activeState)
        assertFalse(probe.tokenPresent)
        assertEquals(AgentPresence.INSTALLED_STOPPED, probe.presence)
    }

    @Test
    fun aProbeOfAMissingUnitIsNotInstalled() {
        // `systemctl is-active` prints `inactive` for a unit that does not exist, so the load state
        // is what separates the two cases.
        val missing = AgentInstaller.parseProbe("0\ninactive\nnot-found\nbaft-token=absent\n")
        assertEquals(AgentPresence.NOT_INSTALLED, missing.presence)

        val inactive = AgentInstaller.parseProbe("0\ninactive\nloaded\nbaft-token=present\n")
        assertEquals(AgentPresence.INSTALLED_STOPPED, inactive.presence)

        val masked = AgentInstaller.parseProbe("0\ninactive\nmasked\nbaft-token=present\n")
        assertEquals("a masked unit is not a reason for a second install", AgentPresence.INSTALLED_STOPPED, masked.presence)

        val nonRoot = AgentInstaller.parseProbe("1000\nbaft-token=absent\n")
        assertFalse(nonRoot.isRoot)
    }

    @Test
    fun aNonRootAccountIsNotAllowedToInstall() {
        val probe = AgentInstaller.parseProbe("1000\nactive\nloaded\nbaft-token=present\nbaft-tunnel 0.6.1\n")
        assertFalse(probe.isRoot)
        assertEquals(AgentPresence.RUNNING, probe.presence)
    }

    @Test
    fun aTokenWithWhitespaceOrALengthOutOfRangeIsRefused() {
        assertNull(AgentInstaller.cleanToken("   "))
        assertNull(AgentInstaller.cleanToken("btops_1_secret with space"))
        assertNull(AgentInstaller.cleanToken("short"))
        assertEquals(
            "btops_1_abcdef0123456789",
            AgentInstaller.cleanToken("  btops_1_abcdef0123456789\n"),
        )
    }

    @Test
    fun theOutputTailRemovesASecretLine() {
        val tail = AgentInstaller.tail("start\n--token=abcd1234\nfinished\n", lines = 3)
        assertEquals(3, tail.size)
        assertTrue(tail[1].contains("token=***"))
        assertFalse(tail[1].contains("abcd1234"))
    }
}
