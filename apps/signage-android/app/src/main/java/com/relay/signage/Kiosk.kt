package com.relay.signage

import android.app.Activity
import android.app.ActivityManager
import android.app.admin.DeviceAdminReceiver
import android.app.admin.DevicePolicyManager
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.provider.Settings.canDrawOverlays

private fun open(context: Context) =
    context.startActivity(Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))

/** Opens the app when the device turns on, and again after an update, if that was asked for in the menu. */
class StartReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != Intent.ACTION_BOOT_COMPLETED && intent.action != Intent.ACTION_MY_PACKAGE_REPLACED) return
        val settings = Settings(context)
        if (settings.startAtPowerOn && settings.relay != null) open(context)
    }
}

/** Named as the device's owner on a dedicated device (`adb shell dpm set-device-owner`, README.md). */
class KioskAdmin : DeviceAdminReceiver() {
    /**
     * The lock ends with the app's process, and Android tells the device's owner. It then shows what was open before, which is most
     * often the Home screen, so the app opens itself again unless somebody chose to close it.
     */
    override fun onLockTaskModeExiting(context: Context, intent: Intent) {
        if (Settings(context).kiosk) open(context)
    }
}

object Kiosk {
    private fun isOwner(context: Context) =
        context.getSystemService(DevicePolicyManager::class.java)?.isDeviceOwnerApp(context.packageName) == true

    /** Android lets an app open itself from the background only when it owns the device or may draw over others. */
    fun mayStartItself(context: Context) = isOwner(context) || canDrawOverlays(context)

    /** On a dedicated device, keep people in the app: no Home, no notifications, no other apps. Does nothing on any other. */
    fun lock(activity: Activity) {
        if (!isOwner(activity) || isLocked(activity)) return
        val policy = activity.getSystemService(DevicePolicyManager::class.java) ?: return
        val admin = ComponentName(activity, KioskAdmin::class.java)
        policy.setLockTaskPackages(admin, arrayOf(activity.packageName))
        policy.setKeyguardDisabled(admin, true)
        Settings(activity).kiosk = true
        activity.startLockTask()
    }

    fun unlock(activity: Activity) {
        Settings(activity).kiosk = false
        if (isLocked(activity)) activity.stopLockTask()
    }

    fun isLocked(context: Context) =
        context.getSystemService(ActivityManager::class.java)?.lockTaskModeState == ActivityManager.LOCK_TASK_MODE_LOCKED
}
